//! Subscription limits, read through each agent's own command so that sheepdg
//! never handles their credentials.

use std::{
    io::{self, BufRead, BufReader, Read, Write},
    path::Path,
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver},
    time::Duration,
};

use regex::Regex;
use serde_json::{json, Value};

use crate::{
    error::Result,
    i18n::{text, LocalizedContext},
    worker, Agent, Paths,
};

const TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub enum Window {
    Session,
    Week,
    Hours(u64),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Reset {
    At(i64),
    /// Claude Code prints a local time without a year.
    Text(String),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Limit {
    pub window: Window,
    /// Set when the limit covers one model and is counted apart from the rest.
    pub model: Option<String>,
    pub used_percent: u8,
    pub resets: Option<Reset>,
}

pub struct Usage {
    pub agent: Agent,
    /// `None` when the agent is not installed.
    pub limits: Result<Option<Vec<Limit>>>,
    pub reset_credits: Option<ResetCredits>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ResetCredits {
    pub count: u64,
    pub first_expiry: Option<i64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ResetOutcome {
    Reset,
    NothingToReset,
    NoCredit,
    Unconfirmed,
}

pub(crate) fn agents() -> impl Iterator<Item = Agent> {
    Agent::ALL
        .iter()
        .copied()
        .filter(|agent| agent.spec().usage.is_some())
}

/// Reads the requested agents at once. The channel closes after the last one.
pub(crate) fn start(paths: &Paths, agents: impl IntoIterator<Item = Agent>) -> Receiver<Usage> {
    let (results, receiver) = mpsc::channel();
    for agent in agents {
        let Some(read) = agent.spec().usage else {
            continue;
        };
        let (results, paths) = (results.clone(), paths.clone());
        worker::spawn(256 * 1024, move || {
            let _ = results.send(read(paths.agent_home(agent)));
        });
    }
    receiver
}

fn spawn(command: &mut Command) -> Result<Option<Child>> {
    match command.stderr(Stdio::null()).stdout(Stdio::piped()).spawn() {
        Ok(child) => Ok(Some(child)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).localized_context(|| text::READ_USAGE),
    }
}

/// Runs `read` on the output of `child`, which is stopped afterwards or when
/// it takes too long.
fn output<T: Send + 'static>(
    mut child: Child,
    read: impl FnOnce(BufReader<std::process::ChildStdout>) -> Option<T> + Send + 'static,
) -> Result<T> {
    let stdout = child.stdout.take().localized_context(|| text::READ_USAGE)?;
    let (result, receiver) = mpsc::channel();
    worker::spawn(128 * 1024, move || {
        let _ = result.send(read(BufReader::new(stdout)));
    });
    let value = receiver.recv_timeout(TIMEOUT).ok().flatten();
    let _ = child.kill();
    let _ = child.wait();
    value.localized_context(|| text::READ_USAGE)
}

/// `/usage` is answered by Claude Code itself, without a model request.
pub(crate) fn claude(home: &Path) -> Usage {
    Usage {
        agent: Agent::Claude,
        limits: read_claude(home),
        reset_credits: None,
    }
}

fn read_claude(home: &Path) -> Result<Option<Vec<Limit>>> {
    let cwd = tempfile::tempdir()?;
    let mut command = Command::new("claude");
    command
        .args(["-p", "/usage", "--output-format", "json", "--tools", ""])
        .args(["--setting-sources", "", "--strict-mcp-config"])
        .arg("--no-session-persistence")
        .env_remove("CLAUDECODE")
        .current_dir(cwd.path())
        .stdin(Stdio::null());
    // Setting the default folder explicitly makes Claude Code look for a
    // different sign-in on some platforms, so pass on only a custom one.
    if std::env::var_os("CLAUDE_CONFIG_DIR").is_some() {
        command.env("CLAUDE_CONFIG_DIR", home);
    }
    let Some(child) = spawn(&mut command)? else {
        return Ok(None);
    };
    let answer: Value = output(child, |stdout| {
        serde_json::from_reader(stdout.take(256 * 1024)).ok()
    })?;
    let limits = parse_claude(answer["result"].as_str().unwrap_or_default());
    Some(limits)
        .filter(|limits| !limits.is_empty())
        .map(Some)
        .localized_context(|| text::NO_USAGE)
}

fn parse_claude(report: &str) -> Vec<Limit> {
    let line = Regex::new(
        r"(?m)^Current (session|week)(?: \(([^)]+)\))?: (\d+)% used(?:.*?\bresets ([^(\n]+))?",
    )
    .expect("valid pattern");
    line.captures_iter(report)
        .filter_map(|row| {
            Some(Limit {
                window: if &row[1] == "session" {
                    Window::Session
                } else {
                    Window::Week
                },
                model: row
                    .get(2)
                    .map(|name| name.as_str())
                    .filter(|name| *name != "all models")
                    .map(str::to_owned),
                used_percent: row[3].parse::<u64>().ok()?.min(100) as u8,
                resets: row
                    .get(4)
                    .map(|at| Reset::Text(at.as_str().trim().to_owned())),
            })
        })
        .collect()
}

pub(crate) fn codex(home: &Path) -> Usage {
    let (limits, reset_credits) =
        match codex_request(home, json!({"id": 2, "method": "account/rateLimits/read"})) {
            Ok(Some(answer)) => {
                let result = &answer["result"];
                let limits = codex_limits(result);
                (
                    Some(limits)
                        .filter(|limits| !limits.is_empty())
                        .map(Some)
                        .localized_context(|| text::NO_USAGE),
                    codex_credits(result),
                )
            }
            Ok(None) => (Ok(None), None),
            Err(error) => (Err(error), None),
        };
    Usage {
        agent: Agent::Codex,
        limits,
        reset_credits,
    }
}

pub(crate) fn start_reset(paths: &Paths, key: String) -> Receiver<ResetOutcome> {
    let (sender, receiver) = mpsc::channel();
    let home = paths.agent_home(Agent::Codex).to_owned();
    worker::spawn(256 * 1024, move || {
        let outcome = codex_request(
            &home,
            json!({
                "id": 2, "method": "account/rateLimitResetCredit/consume",
                "params": {"idempotencyKey": key},
            }),
        )
        .ok()
        .flatten()
        .as_ref()
        .map_or(ResetOutcome::Unconfirmed, reset_outcome);
        let _ = sender.send(outcome);
    });
    receiver
}

fn codex_request(home: &Path, request: Value) -> Result<Option<Value>> {
    let mut command = Command::new("codex");
    command
        .arg("app-server")
        .env("CODEX_HOME", home)
        .stdin(Stdio::piped());
    let Some(mut child) = spawn(&mut command)? else {
        return Ok(None);
    };
    let mut stdin = child.stdin.take().localized_context(|| text::READ_USAGE)?;
    let answer = output(child, move |stdout| {
        let mut send = |message: Value| writeln!(stdin, "{message}").ok();
        send(json!({"id": 1, "method": "initialize", "params": {
            "clientInfo": {"name": "sheepdg", "version": env!("CARGO_PKG_VERSION")}
        }}))?;
        for line in stdout.lines() {
            let message: Value = serde_json::from_str(&line.ok()?).unwrap_or_default();
            if message["id"] == 1 {
                message.get("result")?;
                if message.get("error").is_some() {
                    return None;
                }
                send(json!({"method": "initialized"}))?;
                send(request.clone())?;
            } else if message["id"] == 2 {
                return Some(message);
            }
        }
        None
    })?;
    Ok(Some(answer))
}

fn codex_credits(answer: &Value) -> Option<ResetCredits> {
    let credits = &answer["rateLimitResetCredits"];
    Some(ResetCredits {
        count: credits["availableCount"].as_u64()?,
        first_expiry: credits["credits"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|credit| credit["expiresAt"].as_i64())
            .min(),
    })
}

fn reset_outcome(answer: &Value) -> ResetOutcome {
    if answer.get("error").is_some() {
        return ResetOutcome::Unconfirmed;
    }
    match answer["result"]["outcome"].as_str() {
        Some("reset" | "alreadyRedeemed") => ResetOutcome::Reset,
        Some("nothingToReset") => ResetOutcome::NothingToReset,
        Some("noCredit") => ResetOutcome::NoCredit,
        _ => ResetOutcome::Unconfirmed,
    }
}

fn codex_limits(answer: &Value) -> Vec<Limit> {
    let single = &answer["rateLimits"];
    let groups: Vec<&Value> = match answer["rateLimitsByLimitId"].as_object() {
        Some(groups) if !groups.is_empty() => groups.values().collect(),
        _ => vec![single],
    };
    groups
        .into_iter()
        .flat_map(|group| {
            let model = group["limitName"].as_str().map(str::to_owned);
            [&group["primary"], &group["secondary"]]
                .into_iter()
                .filter_map(move |row| {
                    let window = match row["windowDurationMins"].as_u64() {
                        Some(300) | None => Window::Session,
                        Some(10_080) => Window::Week,
                        Some(minutes) => Window::Hours(minutes.div_ceil(60)),
                    };
                    Some(Limit {
                        window,
                        model: model.clone(),
                        used_percent: row["usedPercent"].as_f64()?.round().clamp(0.0, 100.0) as u8,
                        resets: row["resetsAt"].as_i64().map(Reset::At),
                    })
                })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_reset_credits_keep_the_count_and_first_expiry() {
        for credits in [
            Value::Null,
            json!({"availableCount": 0, "credits": null}),
            json!({"availableCount": 2, "credits": [
                {"expiresAt": 20, "status": "available"},
                {"expiresAt": null, "status": "available"},
                {"expiresAt": 10, "status": "available"}
            ]}),
        ] {
            let expected = match credits["availableCount"].as_u64() {
                Some(0) => Some(ResetCredits {
                    count: 0,
                    first_expiry: None,
                }),
                Some(2) => Some(ResetCredits {
                    count: 2,
                    first_expiry: Some(10),
                }),
                _ => None,
            };
            assert_eq!(
                codex_credits(&json!({"rateLimitResetCredits": credits})),
                expected
            );
        }
    }

    #[test]
    fn codex_reset_outcomes_require_a_known_success_reply() {
        for (outcome, expected) in [
            ("reset", ResetOutcome::Reset),
            ("alreadyRedeemed", ResetOutcome::Reset),
            ("nothingToReset", ResetOutcome::NothingToReset),
            ("noCredit", ResetOutcome::NoCredit),
            ("unknown", ResetOutcome::Unconfirmed),
        ] {
            assert_eq!(
                reset_outcome(&json!({"result": {"outcome": outcome}})),
                expected
            );
        }
        assert_eq!(
            reset_outcome(&json!({"error": {"code": -1}, "result": {"outcome": "reset"}})),
            ResetOutcome::Unconfirmed,
        );
    }

    #[test]
    fn claude_report_separates_the_model_with_its_own_limit() {
        let limits = parse_claude(
            "You are using your subscription\n\n\
             Current session: 11% used · 1h 45m of 5h · resets Jan 2, 4:40am (Asia/Taipei)\n\
             Current week (all models): 65% used · day 6 of 7 · resets Jan 3, 9pm (Asia/Taipei)\n\
             Current week (Fable): 100% used\n\n\
             Last 24h · 42% used elsewhere\n",
        );
        let row = |window, model: Option<&str>, used_percent, resets: Option<&str>| Limit {
            window,
            model: model.map(str::to_owned),
            used_percent,
            resets: resets.map(|at| Reset::Text(at.into())),
        };
        assert_eq!(
            limits,
            [
                row(Window::Session, None, 11, Some("Jan 2, 4:40am")),
                row(Window::Week, None, 65, Some("Jan 3, 9pm")),
                row(Window::Week, Some("Fable"), 100, None),
            ]
        );
        assert!(parse_claude("Not signed in").is_empty());
    }

    #[test]
    fn codex_answer_uses_every_limit_group() {
        let general = json!({"limitName": null,
            "primary": {"usedPercent": 40, "windowDurationMins": 300, "resetsAt": 10},
            "secondary": {"usedPercent": 55.4, "windowDurationMins": 10080, "resetsAt": 20}});
        let limits = codex_limits(&json!({"rateLimits": general.clone()}));
        assert_eq!(limits.len(), 2);
        assert_eq!(
            (&limits[1].window, limits[1].used_percent),
            (&Window::Week, 55)
        );
        assert_eq!(limits[1].resets, Some(Reset::At(20)));

        let limits = codex_limits(
            &json!({"rateLimits": general.clone(), "rateLimitsByLimitId": {
                "codex": general,
                "other": {"limitName": "Mini", "primary": {"usedPercent": 1, "windowDurationMins": 1440}, "secondary": null}
            }}),
        );
        assert_eq!(limits.len(), 3);
        assert_eq!(limits[2].model.as_deref(), Some("Mini"));
        assert_eq!(limits[2].window, Window::Hours(24));
        assert!(codex_limits(&Value::Null).is_empty());
    }
}
