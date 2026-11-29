use std::{
    collections::BTreeMap,
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{bail, Context, Result};
use serde::Deserialize;
use serde_json::Value;

use crate::{Agent, SessionKey};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub struct HcStatus {
    pub app: Option<String>,
    pub state: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub struct HcTerminal {
    pub address: String,
    pub state: String,
    pub name: Option<String>,
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    pub cwd: Option<PathBuf>,
    pub created_ms: Option<i64>,
    /// Time of the reported status change, which can be absent.
    pub status_ms: Option<i64>,
    pub status: Option<HcStatus>,
}

impl HcTerminal {
    pub fn session_key(&self) -> Option<SessionKey> {
        if self.state != "live" || self.labels.get("sheepdg")?.as_str() != "1" {
            return None;
        }
        let agent = match self.labels.get("agent")?.as_str() {
            "claude" => Agent::Claude,
            "codex" => Agent::Codex,
            _ => return None,
        };
        let id = self.labels.get("session_id")?;
        (!id.trim().is_empty()).then(|| SessionKey {
            agent,
            id: id.clone(),
        })
    }
}

#[derive(Deserialize)]
struct TerminalList {
    terminals: Vec<TerminalSummary>,
}

#[derive(Deserialize)]
struct TerminalSummary {
    address: String,
    state: String,
}

pub struct HcClient {
    pub(crate) executable: OsString,
}

impl Default for HcClient {
    fn default() -> Self {
        Self::new("hc")
    }
}

impl HcClient {
    pub fn new(executable: impl Into<OsString>) -> Self {
        Self {
            executable: executable.into(),
        }
    }

    pub fn live_terminals(&self) -> Result<Vec<HcTerminal>> {
        let list: TerminalList = serde_json::from_value(self.request(&["ls", "--all", "--json"])?)
            .context("無法解析 Herdr 終端機清單")?;
        let mut terminals = Vec::new();
        for summary in list.terminals.into_iter().filter(|row| row.state == "live") {
            if let Some(terminal) = self.live_terminal(&summary.address)? {
                terminals.push(terminal);
            }
        }
        Ok(terminals)
    }

    fn request(&self, args: &[impl AsRef<OsStr>]) -> Result<Value> {
        let verb = args[0].as_ref().to_string_lossy();
        let output = Command::new(&self.executable)
            .args(args)
            .output()
            .with_context(|| format!("無法執行 hc {verb}"))?;
        let json = serde_json::from_slice::<Value>(&output.stdout);
        if let Some(error) = json.as_ref().ok().and_then(|value| value.get("error")) {
            return Err(HcError(error.clone()).into());
        }
        if !output.status.success() {
            if let Ok(value) = serde_json::from_slice::<Value>(&output.stderr) {
                if let Some(error) = value.get("error") {
                    return Err(HcError(error.clone()).into());
                }
            }
            bail!(
                "hc {verb} 執行失敗（{}）{}",
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        json.with_context(|| format!("無法解析 hc {verb} 的回應"))
    }
}

#[derive(Debug)]
struct HcError(Value);

impl std::fmt::Display for HcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Herdr 回報錯誤 {}", self.0)
    }
}

impl std::error::Error for HcError {}

fn is_error(error: &anyhow::Error, kind: &str) -> bool {
    error
        .downcast_ref::<HcError>()
        .is_some_and(|error| error.0["kind"] == kind)
}

pub struct StartTerminal<'a> {
    pub folder: &'a Path,
    pub name: &'a str,
    pub agent: &'a str,
    pub session: Option<&'a SessionKey>,
    pub argv: &'a [&'a str],
}

#[derive(Debug, Eq, PartialEq)]
pub struct OpenedTerminal {
    pub address: String,
    pub name: String,
}

pub trait Herdr {
    fn live_terminals(&self) -> Result<Vec<HcTerminal>>;
    fn start(&self, terminal: StartTerminal<'_>) -> Result<OpenedTerminal>;
    fn attach(&self, address: &str) -> Result<()>;

    fn live_terminal(&self, address: &str) -> Result<Option<HcTerminal>> {
        Ok(self
            .live_terminals()?
            .into_iter()
            .find(|terminal| terminal.address == address && terminal.state == "live"))
    }

    fn label_session(&self, _address: &str, _id: &str) -> Result<()> {
        bail!("Herdr 無法設定對話標籤")
    }

    fn kill(&self, _address: &str) -> Result<()> {
        bail!("Herdr 無法關閉終端機")
    }
}

impl Herdr for HcClient {
    fn live_terminals(&self) -> Result<Vec<HcTerminal>> {
        self.live_terminals()
    }

    fn start(&self, terminal: StartTerminal<'_>) -> Result<OpenedTerminal> {
        if !terminal.folder.is_dir() {
            bail!("資料夾不存在：{}", terminal.folder.display());
        }
        let base = terminal_name(terminal.name, terminal.agent);
        let agent = format!("agent={}", terminal.agent);
        let session_label = terminal.session.map(|key| format!("session_id={}", key.id));
        let launch_label = (terminal.agent == "codex" && terminal.session.is_none())
            .then(|| format!("launch_ms={}", now_ms()));
        for attempt in 1..=100 {
            let name = if attempt == 1 {
                base.clone()
            } else {
                let suffix = format!("-{attempt}");
                format!("{}{suffix}", &base[..base.len().min(32 - suffix.len())])
            };
            let mut args = vec![
                OsStr::new("run"),
                OsStr::new("--bg"),
                OsStr::new("--json"),
                OsStr::new("--outlive-parent"),
                OsStr::new("--no-notify"),
                OsStr::new("--cwd"),
                terminal.folder.as_os_str(),
                OsStr::new("--name"),
                OsStr::new(&name),
                OsStr::new("--label"),
                OsStr::new("sheepdg=1"),
                OsStr::new("--label"),
                OsStr::new(&agent),
            ];
            if let Some(label) = session_label.as_ref().or(launch_label.as_ref()) {
                args.extend([OsStr::new("--label"), OsStr::new(label)]);
            }
            args.push(OsStr::new("--"));
            args.extend(terminal.argv.iter().map(OsStr::new));
            match self.request(&args) {
                Err(error) if is_error(&error, "name_taken") => {
                    // Another sheepdg may have resumed this session while we were starting it.
                    if let Some(session) = terminal.session {
                        if let Some(live) = find_live(self.live_terminals()?, session) {
                            return Ok(opened_live(live));
                        }
                    }
                }
                result => {
                    let reply = result?;
                    if reply["state"] == "finished" {
                        bail!("Herdr 終端機「{name}」已結束");
                    }
                    let address = reply["address"]
                        .as_str()
                        .filter(|address| !address.is_empty())
                        .context("Herdr 未回傳新終端機的位址")?;
                    return Ok(OpenedTerminal {
                        address: address.into(),
                        name,
                    });
                }
            }
        }
        bail!("Herdr 沒有可用的終端機名稱「{base}」");
    }

    fn live_terminal(&self, address: &str) -> Result<Option<HcTerminal>> {
        let details = match self.request(&["get", "--json", address]) {
            Err(error) if is_error(&error, "not_found") => return Ok(None),
            result => result?,
        };
        let terminal: HcTerminal = serde_json::from_value(details)
            .with_context(|| format!("無法解析 Herdr 終端機 {address}"))?;
        Ok((terminal.state == "live").then_some(terminal))
    }

    fn label_session(&self, address: &str, id: &str) -> Result<()> {
        self.request(&["label", "--json", address, &format!("session_id={id}")])?;
        Ok(())
    }

    fn kill(&self, address: &str) -> Result<()> {
        match self.request(&["kill", "--json", address]) {
            Err(error) if is_error(&error, "not_found") => Ok(()),
            result => result.map(|_| ()),
        }
    }

    fn attach(&self, address: &str) -> Result<()> {
        let status = Command::new(&self.executable)
            .args(["attach", address])
            .status()
            .context("無法執行 hc attach")?;
        if !status.success() {
            bail!("hc attach 執行失敗（{status}）");
        }
        Ok(())
    }
}

pub(crate) fn find_live(terminals: Vec<HcTerminal>, key: &SessionKey) -> Option<HcTerminal> {
    terminals
        .into_iter()
        .filter(|terminal| terminal.session_key().as_ref() == Some(key))
        .max_by(|a, b| (a.created_ms, &a.address).cmp(&(b.created_ms, &b.address)))
}

pub(crate) fn opened_live(terminal: HcTerminal) -> OpenedTerminal {
    OpenedTerminal {
        name: terminal.name.unwrap_or_else(|| terminal.address.clone()),
        address: terminal.address,
    }
}

fn terminal_name(title: &str, fallback: &str) -> String {
    let ascii = deunicode::deunicode(title).to_ascii_lowercase();
    let slug = ascii
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    let slug = slug.trim_start_matches(|c: char| !c.is_ascii_alphanumeric());
    let slug = if slug
        .strip_prefix('t')
        .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()))
    {
        format!("{fallback}-{slug}")
    } else {
        slug.to_owned()
    };
    let name = slug[..slug.len().min(32)].trim_end_matches('-');
    if name.is_empty() {
        fallback.to_owned()
    } else {
        name.to_owned()
    }
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| {
            duration.as_millis().min(i64::MAX as u128) as i64
        })
}
