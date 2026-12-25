//! Synthetic hc and Claude processes for the PTY tests and screenshot fixtures.
mod support;

use std::{
    env,
    fmt::Write as _,
    fs,
    io::{self, BufRead, Read, Write},
    path::Path,
};

use serde_json::Value;
use sheepdg::{
    bail, ensure,
    error::{Context, Result},
};

const DATA: u8 = 0;
const CREDIT: u8 = 1;
const CLOSE: u8 = 2;
const RESIZE: u8 = 3;
const TERMINAL: u32 = 7;

fn receive(reader: &mut impl Read) -> Result<(u32, u8, Vec<u8>)> {
    let mut header = [0; 9];
    reader.read_exact(&mut header)?;
    let channel = u32::from_le_bytes(header[..4].try_into()?);
    let size = u32::from_le_bytes(header[5..].try_into()?);
    let mut payload = vec![0; size as usize];
    reader.read_exact(&mut payload)?;
    Ok((channel, header[4], payload))
}

fn send(writer: &mut impl Write, channel: u32, kind: u8, payload: &[u8]) -> Result<()> {
    writer.write_all(&channel.to_le_bytes())?;
    writer.write_all(&[kind])?;
    writer.write_all(&u32::try_from(payload.len())?.to_le_bytes())?;
    writer.write_all(payload)?;
    writer.flush()?;
    Ok(())
}

fn reply(request: &Value, result: &str) -> String {
    format!(
        r#"{{"jsonrpc": "2.0", "id": {}, "result": {result}}}"#,
        request["id"]
    )
}

fn wrap(text: &str, marker: &str) -> String {
    let mut output = marker.to_owned();
    let mut width = marker.chars().count();
    for word in text.split_whitespace() {
        let word_width = word.chars().count();
        if width > 2 && width + 1 + word_width > 44 {
            output.push_str("\n  ");
            width = 2;
        } else if width > 2 {
            output.push(' ');
            width += 1;
        }
        output.push_str(word);
        width += word_width;
    }
    output
}

fn transcript(path: &Path) -> Result<String> {
    let (language, user, assistant): (String, String, String) =
        serde_json::from_slice(&fs::read(path)?)?;
    let (user, assistant) = if language == "en" {
        (wrap(&user, "❯ "), wrap(&assistant, "● "))
    } else {
        let (first, rest) = assistant
            .split_once('。')
            .context("missing sentence break")?;
        (format!("❯ {user}"), format!("● {first}。\n  {rest}"))
    };
    Ok(format!("{user}\n\n{assistant}").replace('\n', "\r\n"))
}

fn connect(path: Option<&Path>, links: bool) -> Result<()> {
    let mut reader = io::stdin().lock();
    let mut writer = io::stdout().lock();
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let hello: Value = serde_json::from_str(&line)?;
    ensure!(hello["method"] == "hello" && hello["params"]["framed"] == true);
    writeln!(writer, "{}", reply(&hello, "{}"))?;
    writer.flush()?;

    let (channel, kind, payload) = receive(&mut reader)?;
    let request: Value = serde_json::from_slice(&payload)?;
    ensure!(channel == 0 && kind == DATA && request["method"] == "terminal.attach");
    let params = &request["params"];
    let observe = params["observe"]
        .as_bool()
        .context("missing observe flag")?;
    let attached = reply(&request, r#"{"channel": 7, "resize_notifications": true}"#);
    send(&mut writer, 0, DATA, attached.as_bytes())?;
    if observe {
        send(&mut writer, TERMINAL, RESIZE, &[100, 0, 30, 0])?;
    }
    if links {
        send(&mut writer, TERMINAL, DATA, b"\x18\x1b[!p")?;
    }
    send(
        &mut writer,
        TERMINAL,
        DATA,
        b"\x1b[2J\x1b[H\x1b[?2004h\x1b[?1000h\x1b[?1006h",
    )?;
    let first_paint = match path {
        Some(path) => transcript(path)?,
        None => format!(
            "{} {} {}x{}",
            if observe { "VIEW" } else { "EDIT" },
            params["terminal"].as_str().context("missing terminal")?,
            params["cols"],
            params["rows"],
        ),
    };
    send(&mut writer, TERMINAL, DATA, first_paint.as_bytes())?;
    if links {
        if observe {
            send(
                &mut writer,
                TERMINAL,
                DATA,
                b"\x1b[?9001l\r\n\x1b]8;;result.png\x07OPEN LINK\x1b]8;;\x07",
            )?;
        } else {
            send(&mut writer, TERMINAL, DATA, b"\r\nOPEN LINK\x1b[?90")?;
            send(&mut writer, TERMINAL, DATA, b"01l\r\nLINK READY")?;
        }
    }

    loop {
        let (channel, kind, payload) = receive(&mut reader)?;
        ensure!(
            channel == TERMINAL,
            "Condition failed: `channel == TERMINAL` ({} vs {})",
            channel,
            TERMINAL,
        );
        match kind {
            CREDIT => continue,
            CLOSE => break,
            _ => ensure!(!observe, "observer wrote to terminal"),
        }
        if kind == RESIZE {
            let [a, b, c, d] = payload[..] else {
                bail!("invalid resize payload");
            };
            let cols = u16::from_le_bytes([a, b]);
            let rows = u16::from_le_bytes([c, d]);
            send(
                &mut writer,
                TERMINAL,
                DATA,
                format!("\r\nSIZE {cols}x{rows}").as_bytes(),
            )?;
        } else if payload == b"exit-fixture" {
            send(&mut writer, TERMINAL, CLOSE, br#"{"reason":"exited"}"#)?;
            break;
        } else {
            let mut response = String::from("\r\nKEY ");
            for byte in payload {
                write!(response, "{byte:02x}")?;
            }
            send(&mut writer, TERMINAL, DATA, response.as_bytes())?;
        }
    }
    Ok(())
}

fn main() -> std::process::ExitCode {
    support::exit(run())
}

fn run() -> Result<()> {
    let mut args = env::args_os().skip(1);
    match args.next().as_deref().and_then(|arg| arg.to_str()) {
        Some("connect") => connect(args.next().as_deref().map(Path::new), false),
        Some("connect-links") => connect(None, true),
        _ => bail!("expected connect or connect-links"),
    }
}
