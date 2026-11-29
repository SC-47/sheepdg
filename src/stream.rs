//! A single framed hc connection per attached pane. Dropping it closes only
//! the local transport. The program and its PTY belong to herdr-core.
use std::{
    io::{BufRead, BufReader, Read, Write},
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver, Sender, SyncSender, TryRecvError},
    thread,
};

use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};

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
    Resize(Grid),
    End(String),
}

pub trait TerminalStream {
    fn input(&self, bytes: Vec<u8>);
    fn resize(&self, size: Grid);
    fn poll(&self) -> Result<Option<Update>>;
}

pub trait StreamSource {
    fn connect(&self, address: &str, observe: bool, size: Grid) -> Result<Box<dyn TerminalStream>>;
}

struct Connection {
    child: Option<Child>,
    observe: bool,
    commands: Sender<(u8, Vec<u8>)>,
    events: Receiver<Result<Update>>,
}

impl StreamSource for HcClient {
    fn connect(&self, address: &str, observe: bool, size: Grid) -> Result<Box<dyn TerminalStream>> {
        let mut child = Command::new(&self.executable)
            .arg("connect")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("無法執行 hc connect")?;
        let stdin = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        let (send, events) = mpsc::sync_channel(16);
        let (commands, pending) = mpsc::channel();
        let attach = json!({"terminal":address, "cols":size.cols, "rows":size.rows,
            "observe":observe, "resize_notifications":observe});
        let credits = commands.clone();
        thread::spawn(move || {
            if let Err(e) = pump(
                BufReader::new(stdout),
                stdin,
                attach,
                pending,
                credits,
                &send,
            ) {
                let _ = send.send(Err(e.context("Herdr 串流中斷")));
            }
        });
        Ok(Box::new(Connection {
            child: Some(child),
            observe,
            commands,
            events,
        }))
    }
}

impl TerminalStream for Connection {
    fn input(&self, bytes: Vec<u8>) {
        if !self.observe && !bytes.is_empty() {
            let _ = self.commands.send((DATA, bytes));
        }
    }

    fn resize(&self, size: Grid) {
        if !self.observe {
            let bytes = [size.cols.to_le_bytes(), size.rows.to_le_bytes()].concat();
            let _ = self.commands.send((RESIZE, bytes));
        }
    }

    fn poll(&self) -> Result<Option<Update>> {
        match self.events.try_recv() {
            Ok(update) => update.map(Some),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => bail!("Herdr 連線已關閉"),
        }
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        // This also cancels a stalled handshake or a blocked pipe write.
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            thread::spawn(move || child.wait());
        }
    }
}

fn rpc(id: u8, method: &str, params: Value) -> Value {
    json!({"jsonrpc":"2.0", "id":id, "method":method, "params":params})
}

fn result(bytes: &[u8], id: u8) -> Result<Value> {
    let mut reply: Value = serde_json::from_slice(bytes)?;
    ensure!(reply["id"] == id, "Herdr 回應識別碼錯誤");
    if let Some(error) = reply.get("error") {
        bail!("Herdr 回報錯誤 {error}");
    }
    Ok(reply.get_mut("result").context("缺少 Herdr 回應")?.take())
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
    ensure!(length <= MAX_FRAME, "Herdr 訊框過大");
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
    events: &SyncSender<Result<Update>>,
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
    write_frame(
        &mut out,
        0,
        DATA,
        &serde_json::to_vec(&rpc(2, "terminal.attach", attach.clone()))?,
    )?;
    let (channel, kind, bytes) = read_frame(&mut input)?;
    ensure!(channel == 0 && kind == DATA, "缺少 Herdr 連接回應");
    let reply = result(&bytes, 2)?;
    let stream = u32::try_from(reply["channel"].as_u64().context("缺少串流編號")?)?;
    ensure!(stream != 0, "無效的串流編號");
    if attach["observe"] == true {
        ensure!(
            reply["resize_notifications"] == true,
            "此版本的 Herdr 不支援監看尺寸通知"
        );
    }
    let failures = events.clone();
    thread::spawn(move || {
        for (kind, bytes) in commands {
            for chunk in bytes.chunks(64 * 1024) {
                if let Err(e) = write_frame(&mut out, stream, kind, chunk) {
                    let _ = failures.send(Err(e.context("無法寫入 Herdr 串流")));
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
            RESIZE => {
                ensure!(bytes.len() == 4, "無效的終端機尺寸");
                Update::Resize(Grid::new(
                    u16::from_le_bytes(bytes[..2].try_into()?),
                    u16::from_le_bytes(bytes[2..].try_into()?),
                ))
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
