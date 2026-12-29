//! A single framed hc connection per attached pane. Dropping it closes only
//! the local transport. The program and its PTY belong to herdr-core.
use std::{
    io::{BufRead, BufReader, Read, Write},
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver, SendError, Sender, SyncSender, TryRecvError},
    task::Waker,
};

use crate::{bail, ensure, error::Result};
use serde_json::{json, Value};

use crate::i18n::{text, LocalizedContext};
use crate::HcClient;

const DATA: u8 = 0;
const CREDIT: u8 = 1;
const CLOSE: u8 = 2;
const RESIZE: u8 = 3;
const MAX_FRAME: usize = 16 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grid {
    pub cols: u16,
    pub rows: u16,
}

impl Grid {
    pub fn new(cols: u16, rows: u16) -> Self {
        Self {
            cols: cols.max(1),
            rows: rows.max(1),
        }
    }
}

pub enum Update {
    Paint(Vec<u8>),
    Size(Grid),
    End(String),
}

pub trait TerminalStream {
    fn input(&self, bytes: Vec<u8>);
    fn resize(&self, size: Grid);
    fn poll(&self) -> Result<Option<Update>>;
}

pub trait StreamSource {
    fn connect(&self, address: &str, size: Grid, observe: bool) -> Result<Box<dyn TerminalStream>>;
}

/// Delivers what a terminal does, and wakes the thread that polls it.
#[derive(Clone)]
struct Events {
    queue: SyncSender<Result<Update>>,
    wake: Waker,
}

impl Events {
    fn send(&self, event: Result<Update>) -> std::result::Result<(), SendError<Result<Update>>> {
        self.queue.send(event)?;
        self.wake.wake_by_ref();
        Ok(())
    }
}

struct Connection {
    // Own the child as soon as the worker starts it, even before the first poll.
    _child_guard: Receiver<ConnectChild>,
    commands: Sender<(u8, Vec<u8>)>,
    events: Receiver<Result<Update>>,
}

impl StreamSource for HcClient {
    fn connect(&self, address: &str, size: Grid, observe: bool) -> Result<Box<dyn TerminalStream>> {
        let mut command = Command::new(&self.executable);
        command
            .arg("connect")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let (own_child, child) = mpsc::channel();
        let (queue, events) = mpsc::sync_channel(16);
        let send = Events {
            queue,
            wake: self.wake.clone(),
        };
        let (commands, pending) = mpsc::channel();
        let mut attach = json!({"terminal":address, "cols":size.cols, "rows":size.rows});
        if observe {
            attach["observe"] = json!(true);
            attach["resize_notifications"] = json!(true);
        }
        let credits = commands.clone();
        std::thread::Builder::new()
            .stack_size(512 * 1024)
            .spawn(move || {
                let mut process = match command.spawn().localized_context(|| text::RUN_CONNECT) {
                    Ok(process) => process,
                    Err(error) => {
                        let _ = send.send(Err(error));
                        return;
                    }
                };
                let stdin = process.stdin.take().unwrap();
                let stdout = process.stdout.take().unwrap();
                if own_child.send(ConnectChild(Some(process))).is_err() {
                    return;
                }
                if let Err(e) = pump(
                    BufReader::new(stdout),
                    stdin,
                    attach,
                    pending,
                    credits,
                    &send,
                ) {
                    let _ = send.send(Err(text::STREAM_INTERRUPTED.caused_by(e).into()));
                }
            })
            .localized_context(|| text::RUN_CONNECT)?;
        Ok(Box::new(Connection {
            _child_guard: child,
            commands,
            events,
        }))
    }
}

impl TerminalStream for Connection {
    fn input(&self, bytes: Vec<u8>) {
        let _ = self.commands.send((DATA, bytes));
    }

    fn resize(&self, size: Grid) {
        let bytes = [size.cols.to_le_bytes(), size.rows.to_le_bytes()].concat();
        let _ = self.commands.send((RESIZE, bytes));
    }

    fn poll(&self) -> Result<Option<Update>> {
        match self.events.try_recv() {
            Ok(update) => update.map(Some),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => bail!(text::CONNECTION_CLOSED.diagnostic()),
        }
    }
}

struct ConnectChild(Option<Child>);

impl Drop for ConnectChild {
    fn drop(&mut self) {
        // This also cancels a stalled handshake or a blocked pipe write.
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            crate::worker::reap(child);
        }
    }
}

fn rpc(id: u8, method: &str, params: Value) -> Value {
    json!({"jsonrpc":"2.0", "id":id, "method":method, "params":params})
}

fn result(bytes: &[u8], id: u8) -> Result<Value> {
    let mut reply: Value = serde_json::from_slice(bytes)?;
    ensure!(reply["id"] == id, text::INVALID_REPLY_ID.diagnostic());
    if let Some(error) = reply.get("error") {
        bail!(text::herdr_error(error).diagnostic());
    }
    Ok(reply
        .get_mut("result")
        .localized_context(|| text::MISSING_REPLY)?
        .take())
}

fn write_frame(out: &mut impl Write, channel: u32, kind: u8, bytes: &[u8]) -> Result<()> {
    let mut header = [0; 9];
    header[..4].copy_from_slice(&channel.to_le_bytes());
    header[4] = kind;
    header[5..].copy_from_slice(&(bytes.len() as u32).to_le_bytes());
    out.write_all(&header)?;
    out.write_all(bytes)?;
    out.flush()?;
    Ok(())
}

fn read_frame(input: &mut impl Read) -> Result<(u32, u8, Vec<u8>)> {
    let mut header = [0; 9];
    input.read_exact(&mut header)?;
    let channel = u32::from_le_bytes(header[..4].try_into()?);
    let length = u32::from_le_bytes(header[5..].try_into()?) as usize;
    ensure!(length <= MAX_FRAME, text::FRAME_TOO_LARGE.diagnostic());
    let mut payload = vec![0; length];
    input.read_exact(&mut payload)?;
    Ok((channel, header[4], payload))
}

fn pump(
    mut input: impl BufRead,
    mut out: impl Write + Send + 'static,
    attach: Value,
    commands: Receiver<(u8, Vec<u8>)>,
    credits: Sender<(u8, Vec<u8>)>,
    events: &Events,
) -> Result<()> {
    writeln!(
        out,
        "{}",
        rpc(1, "hello", json!({"generation":1,"framed":true}))
    )?;
    out.flush()?;
    let mut hello = Vec::new();
    input
        .by_ref()
        .take(MAX_FRAME as u64)
        .read_until(b'\n', &mut hello)?;
    result(&hello, 1)?;
    let observe = attach["observe"] == true;
    write_frame(
        &mut out,
        0,
        DATA,
        &serde_json::to_vec(&rpc(2, "terminal.attach", attach))?,
    )?;
    let (channel, kind, bytes) = read_frame(&mut input)?;
    ensure!(
        channel == 0 && kind == DATA,
        text::MISSING_ATTACH_REPLY.diagnostic()
    );
    let reply = result(&bytes, 2)?;
    let stream = u32::try_from(
        reply["channel"]
            .as_u64()
            .localized_context(|| text::MISSING_STREAM_ID)?,
    )?;
    ensure!(stream != 0, text::INVALID_STREAM_ID.diagnostic());
    if observe {
        let terminal = &reply["terminal"];
        let size = terminal["cols"]
            .as_u64()
            .zip(terminal["rows"].as_u64())
            .and_then(|(cols, rows)| grid(cols.try_into().ok()?, rows.try_into().ok()?));
        if let Some(size) = size {
            events.send(Ok(Update::Size(size)))?;
        }
    }
    let failures = events.clone();
    crate::worker::spawn(128 * 1024, move || {
        for (kind, bytes) in commands {
            for chunk in bytes.chunks(64 * 1024) {
                if let Err(e) = write_frame(&mut out, stream, kind, chunk) {
                    let _ = failures.send(Err(text::WRITE_STREAM.caused_by(e).into()));
                    return;
                }
            }
        }
    });
    loop {
        let (channel, kind, bytes) = read_frame(&mut input)?;
        if channel != stream {
            continue;
        }
        let length = bytes.len() as u32;
        let update = match kind {
            DATA => Update::Paint(bytes),
            RESIZE if observe => {
                let [a, b, c, d] = bytes[..] else { continue };
                let Some(size) = grid(u16::from_le_bytes([a, b]), u16::from_le_bytes([c, d]))
                else {
                    continue;
                };
                Update::Size(size)
            }
            CLOSE => {
                let reason = serde_json::from_slice::<Value>(&bytes).unwrap_or_default();
                Update::End(reason["reason"].as_str().unwrap_or("closed").into())
            }
            _ => continue,
        };
        if events.send(Ok(update)).is_err() || kind == CLOSE {
            break;
        }
        if kind == DATA {
            credits.send((CREDIT, length.to_le_bytes().to_vec()))?;
        }
    }
    Ok(())
}

fn grid(cols: u16, rows: u16) -> Option<Grid> {
    (cols > 0 && rows > 0).then_some(Grid { cols, rows })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn observer_reports_the_attach_grid_and_resize_before_each_paint() {
        let mut input = b"{\"id\":1,\"result\":{}}\n".to_vec();
        write_frame(
            &mut input,
            0,
            DATA,
            br#"{"id":2,"result":{"channel":7,"terminal":{"cols":44,"rows":17}}}"#,
        )
        .unwrap();
        write_frame(&mut input, 7, DATA, b"initial").unwrap();
        write_frame(&mut input, 7, RESIZE, &[90, 0, 30, 0]).unwrap();
        write_frame(&mut input, 7, DATA, b"replacement").unwrap();
        write_frame(&mut input, 7, CLOSE, b"{}").unwrap();
        let (credits, commands) = mpsc::channel();
        let (queue, updates) = mpsc::sync_channel(16);
        let events = Events {
            queue,
            wake: Waker::noop().clone(),
        };
        pump(
            Cursor::new(input),
            Vec::new(),
            json!({"observe": true, "resize_notifications": true}),
            commands,
            credits,
            &events,
        )
        .unwrap();
        let next = || updates.try_recv().unwrap().unwrap();
        assert!(matches!(next(), Update::Size(Grid { cols: 44, rows: 17 })));
        assert!(matches!(next(), Update::Paint(bytes) if bytes == b"initial"));
        assert!(matches!(next(), Update::Size(Grid { cols: 90, rows: 30 })));
        assert!(matches!(next(), Update::Paint(bytes) if bytes == b"replacement"));
        assert!(matches!(next(), Update::End(_)));
    }
}
