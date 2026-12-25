use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

use crate::{bail, error::Result};
use serde::Deserialize;
use serde_json::Value;

use crate::i18n::{text, Language, LocalizedContext};
use crate::{Agent, SessionKey};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub struct HcStatus {
    pub app: Option<String>,
    pub state: String,
}

impl HcStatus {
    /// Whether the agent ended its turn: `done` is `idle` with unread output.
    fn finished(&self) -> bool {
        matches!(self.state.as_str(), "idle" | "done")
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub struct HcTerminal {
    pub address: String,
    pub state: String,
    pub agent: Option<String>,
    pub name: Option<String>,
    pub title: Option<String>,
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    pub cwd: Option<PathBuf>,
    foreground: Option<Foreground>,
    pub created_ms: Option<i64>,
    /// Time of the reported status change, which can be absent.
    pub status_ms: Option<i64>,
    pub status: Option<HcStatus>,
    /// The terminal whose agent started this one, which ends with it.
    pub parent: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
struct Foreground {
    cwd: Option<PathBuf>,
}

impl HcTerminal {
    /// Whether the agent ended its turn.
    fn finished(&self) -> bool {
        self.status.as_ref().is_some_and(HcStatus::finished)
    }

    /// Whether this is a conversation that waits for its user, and not for a
    /// helper that its agent started in another of these terminals.
    pub(crate) fn idle(&self, terminals: &[Self]) -> bool {
        self.state == "live"
            && self.labels.contains_key("sheepdg")
            && self.finished()
            && !terminals.iter().any(|helper| {
                helper.parent.as_ref() == Some(&self.address)
                    && helper.state == "live"
                    && !helper.finished()
            })
    }

    pub(crate) fn current_dir(&self) -> Option<&Path> {
        self.foreground
            .as_ref()
            .and_then(|foreground| foreground.cwd.as_deref())
            .or(self.cwd.as_deref())
    }

    fn is_shell(&self) -> bool {
        matches!(self.agent.as_deref(), Some("bash" | "zsh" | "fish" | "sh"))
    }

    pub(crate) fn shell_folder(&self) -> Option<&Path> {
        self.cwd
            .as_deref()
            .filter(|_| self.state == "live" && self.is_shell())
    }

    pub(crate) fn shell_label(&self) -> String {
        if let Some(agent) = self.live_incognito_agent() {
            return format!("{agent} · {}", self.address);
        }
        let label = [
            self.title.as_deref(),
            self.name.as_deref(),
            self.agent.as_deref(),
        ]
        .into_iter()
        .flatten()
        .filter_map(|text| text.lines().next())
        .find(|line| !line.trim().is_empty())
        .unwrap_or_default();
        format!("{label} · {}", self.address)
    }

    pub fn session_key(&self) -> Option<SessionKey> {
        if self.state != "live" || self.labels.get("sheepdg")?.as_str() != "1" {
            return None;
        }
        let agent = match self.labels.get("agent")?.as_str() {
            "claude" | "claude-incognito" => Agent::Claude,
            "codex" | "codex-incognito" => Agent::Codex,
            _ => return None,
        };
        let id = self.labels.get("session_id")?;
        (!id.trim().is_empty()).then(|| SessionKey {
            agent,
            id: id.clone(),
        })
    }

    pub(crate) fn live_incognito_agent(&self) -> Option<&str> {
        if self.state != "live" || self.labels.get("sheepdg")?.as_str() != "1" {
            return None;
        }
        let agent = self.labels.get("agent")?.as_str();
        matches!(agent, "claude-incognito" | "codex-incognito").then_some(agent)
    }

    pub(crate) fn pending_launch(&self) -> Option<(Agent, i64)> {
        if self.state != "live"
            || self.labels.get("sheepdg")?.as_str() != "1"
            || self.session_key().is_some()
        {
            return None;
        }
        let agent = discoverable_agent(self.labels.get("agent")?)?;
        let launched = self
            .labels
            .get("launch_ms")
            .and_then(|time| time.parse().ok())
            .or(self.created_ms)?;
        Some((agent, launched))
    }
}

fn discoverable_agent(label: &str) -> Option<Agent> {
    match label {
        "codex" | "codex-incognito" => Some(Agent::Codex),
        "claude-incognito" => Some(Agent::Claude),
        _ => None,
    }
}

#[derive(Deserialize)]
struct TerminalList {
    terminals: Vec<TerminalSummary>,
}

#[derive(Clone, Deserialize, Eq, PartialEq)]
pub(crate) struct TerminalSummary {
    address: String,
    state: String,
    agent: Option<String>,
    cwd: Option<PathBuf>,
    name: Option<String>,
    title: Option<String>,
    created_ms: Option<i64>,
    /// Changes when an agent starts or finishes its turn.
    #[serde(default)]
    status: Value,
    #[serde(default)]
    labels: BTreeMap<String, String>,
}

#[derive(Clone)]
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
        self.terminal_details(&self.terminal_summaries(true)?, &mut Default::default())
    }

    pub(crate) fn terminal_summaries(&self, all: bool) -> Result<Vec<TerminalSummary>> {
        let args = if all {
            &["ls", "--all", "--json"][..]
        } else {
            &["ls", "--json"][..]
        };
        let list: TerminalList = serde_json::from_value(self.request(args)?)
            .localized_context(|| text::INVALID_TERMINAL_LIST)?;
        let mut live = list.terminals;
        live.retain(|row| row.state == "live");
        // The list can arrive in a different order as panes become active.
        live.sort_unstable_by(|a, b| a.address.cmp(&b.address));
        Ok(live)
    }

    /// Reuses details from `known` when a pane's summary is unchanged. Pending
    /// launches still need `hc get` because the foreground directory can
    /// change without changing the summary.
    pub(crate) fn terminal_details(
        &self,
        summaries: &[TerminalSummary],
        known: &mut Vec<(TerminalSummary, HcTerminal)>,
    ) -> Result<Vec<HcTerminal>> {
        let previous = std::mem::take(known);
        let mut terminals = Vec::new();
        for summary in summaries {
            if let Some((_, terminal)) = previous
                .iter()
                .find(|(old, terminal)| old == summary && terminal.pending_launch().is_none())
            {
                known.push((summary.clone(), terminal.clone()));
                terminals.push(terminal.clone());
                continue;
            }
            if let Some(mut terminal) = self.live_terminal(&summary.address)? {
                terminal.agent = terminal.agent.or_else(|| summary.agent.clone());
                if terminal.is_shell() {
                    terminal.cwd = terminal.cwd.or_else(|| summary.cwd.clone());
                    terminal.name = terminal.name.or_else(|| summary.name.clone());
                    terminal.title = terminal.title.or_else(|| summary.title.clone());
                }
                known.push((summary.clone(), terminal.clone()));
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
            .localized_context(|| text::run_hc(&verb))?;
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
            bail!(text::hc_failed(
                verb,
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            )
            .diagnostic());
        }
        json.localized_context(|| text::parse_hc_reply(verb))
    }
}

#[derive(Debug)]
pub(crate) struct HcError(Value);

impl HcError {
    pub(crate) fn message(&self, language: Language) -> String {
        text::herdr_error(&self.0).get(language)
    }
}

impl std::fmt::Display for HcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message(Language::default()))
    }
}

impl std::error::Error for HcError {}

fn is_error(error: &crate::error::Error, kind: &str) -> bool {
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

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OpenedTerminal {
    pub address: String,
    pub name: String,
    pub cwd: Option<PathBuf>,
}

pub trait Herdr {
    fn live_terminals(&self) -> Result<Vec<HcTerminal>>;
    fn start(&self, terminal: StartTerminal<'_>) -> Result<OpenedTerminal>;

    fn live_terminal(&self, address: &str) -> Result<Option<HcTerminal>> {
        Ok(self
            .live_terminals()?
            .into_iter()
            .find(|terminal| terminal.address == address && terminal.state == "live"))
    }

    fn label_session(&self, _address: &str, _id: &str) -> Result<()> {
        bail!(text::CANNOT_LABEL.diagnostic())
    }

    fn kill(&self, _address: &str) -> Result<()> {
        bail!(text::CANNOT_KILL.diagnostic())
    }
}

impl Herdr for HcClient {
    fn live_terminals(&self) -> Result<Vec<HcTerminal>> {
        self.live_terminals()
    }

    fn start(&self, terminal: StartTerminal<'_>) -> Result<OpenedTerminal> {
        if !terminal.folder.is_dir() {
            bail!(text::missing_folder(terminal.folder.display()).diagnostic());
        }
        let base = terminal_name(terminal.name, terminal.agent);
        let agent = format!("agent={}", terminal.agent);
        let session_label = terminal.session.map(|key| format!("session_id={}", key.id));
        let launch_label = (discoverable_agent(terminal.agent).is_some()
            && terminal.session.is_none())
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
                        bail!(text::terminal_finished(name).diagnostic());
                    }
                    let address = reply["address"]
                        .as_str()
                        .filter(|address| !address.is_empty())
                        .localized_context(|| text::MISSING_ADDRESS)?;
                    return Ok(OpenedTerminal {
                        address: address.into(),
                        name,
                        cwd: Some(terminal.folder.to_owned()),
                    });
                }
            }
        }
        bail!(text::name_unavailable(base).diagnostic());
    }

    fn live_terminal(&self, address: &str) -> Result<Option<HcTerminal>> {
        let details = match self.request(&["get", "--json", address]) {
            Err(error) if is_error(&error, "not_found") => return Ok(None),
            result => result?,
        };
        let terminal: HcTerminal =
            serde_json::from_value(details).localized_context(|| text::parse_terminal(address))?;
        Ok((terminal.state == "live").then_some(terminal))
    }

    fn label_session(&self, address: &str, id: &str) -> Result<()> {
        match self.request(&["label", "--json", address, &format!("session_id={id}")]) {
            Err(error) if is_error(&error, "not_found") => Ok(()),
            result => result.map(|_| ()),
        }
    }

    fn kill(&self, address: &str) -> Result<()> {
        match self.request(&["kill", "--json", address]) {
            Err(error) if is_error(&error, "not_found") => Ok(()),
            result => result.map(|_| ()),
        }
    }
}

pub(crate) fn link_live_threads(
    hc: &impl Herdr,
    terminals: &mut [HcTerminal],
    links: Vec<(usize, String)>,
) -> Result<()> {
    for (index, id) in links {
        let terminal = &mut terminals[index];
        hc.label_session(&terminal.address, &id)?;
        terminal.labels.insert("session_id".into(), id);
    }
    Ok(())
}

pub(crate) fn match_pending_threads<'a>(
    terminals: &[HcTerminal],
    agent: Agent,
    threads: impl Iterator<Item = (&'a str, &'a Path, i64)> + Clone,
) -> Vec<(usize, String)> {
    let mut claimed: BTreeSet<_> = terminals
        .iter()
        .filter(|terminal| terminal.state == "live")
        .filter_map(|terminal| terminal.labels.get("session_id").map(String::as_str))
        .collect();
    let mut pending: Vec<_> = terminals
        .iter()
        .enumerate()
        .filter_map(|(index, terminal)| {
            let (pending_agent, launched) = terminal.pending_launch()?;
            if pending_agent != agent {
                return None;
            }
            Some((launched, &terminal.address, index, terminal.current_dir()?))
        })
        .collect();
    // Assign the newest launch first so it cannot lose its thread to an older launch.
    pending.sort_unstable_by(|a, b| b.cmp(a));
    let mut links = Vec::new();
    for (launched, _, index, cwd) in pending {
        let candidate = threads
            .clone()
            .filter(|(id, folder, created)| {
                *folder == cwd && *created >= launched && !claimed.contains(id)
            })
            .map(|(id, _, created)| (created, id))
            .max();
        if let Some((_, id)) = candidate {
            links.push((index, id.to_owned()));
            claimed.insert(id);
        }
    }
    links
}

pub(crate) fn find_live(terminals: Vec<HcTerminal>, key: &SessionKey) -> Option<HcTerminal> {
    terminals
        .into_iter()
        .filter(|terminal| {
            terminal.state == "live" && terminal.labels.get("session_id") == Some(&key.id)
        })
        .max_by(|a, b| (a.created_ms, &a.address).cmp(&(b.created_ms, &b.address)))
}

pub(crate) fn opened_live(terminal: HcTerminal) -> OpenedTerminal {
    let cwd = terminal.current_dir().map(Path::to_owned);
    OpenedTerminal {
        name: terminal.name.unwrap_or_else(|| terminal.address.clone()),
        address: terminal.address,
        cwd,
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn opened_terminal_prefers_foreground_cwd() {
        for (foreground, expected) in [
            (json!({"cwd": "/current"}), "/current"),
            (json!({"cwd": null}), "/launch"),
            (Value::Null, "/launch"),
        ] {
            let terminal = serde_json::from_value(json!({
                "address": "t1", "state": "live", "cwd": "/launch", "foreground": foreground,
            }))
            .unwrap();
            assert_eq!(
                opened_live(terminal).cwd.as_deref(),
                Some(Path::new(expected))
            );
        }
    }
}
