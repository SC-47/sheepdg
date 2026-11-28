use std::{collections::BTreeMap, ffi::OsString, process::Command};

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
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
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
    executable: OsString,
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
        let list = self
            .run(&["ls", "--all", "--json"], false)?
            .context("hc returned no terminal list")?;
        let list: TerminalList =
            serde_json::from_value(list).context("decoding hc terminal list")?;
        let mut terminals = Vec::new();
        for summary in list.terminals.into_iter().filter(|row| row.state == "live") {
            // A terminal may disappear or finish after ls.
            if let Some(details) = self.run(&["get", "--json", &summary.address], true)? {
                let terminal: HcTerminal = serde_json::from_value(details)
                    .with_context(|| format!("decoding hc terminal {}", summary.address))?;
                if terminal.state == "live" {
                    terminals.push(terminal);
                }
            }
        }
        Ok(terminals)
    }

    fn run(&self, args: &[&str], skip_missing: bool) -> Result<Option<Value>> {
        let output = Command::new(&self.executable)
            .args(args)
            .output()
            .with_context(|| format!("running hc {}", args.join(" ")))?;
        let json = serde_json::from_slice::<Value>(&output.stdout);
        if let Ok(value) = &json {
            if let Some(error) = value.get("error") {
                if skip_missing && error["kind"] == "not_found" {
                    return Ok(None);
                }
                bail!("hc {}: {error}", args.join(" "));
            }
        }
        if !output.status.success() {
            bail!(
                "hc {} exited with {}: {}",
                args.join(" "),
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        json.map(Some)
            .with_context(|| format!("decoding hc {}", args.join(" ")))
    }
}
