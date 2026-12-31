//! The user's launchd agents on macOS, such as a job that runs every morning.
//!
//! Only plists in `~/Library/LaunchAgents` that start at set times or intervals
//! are listed. Their files are never
//! edited: a running or stopped agent is changed with `launchctl`.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::UNIX_EPOCH,
};

use serde_json::Value;

use super::{Schedule, ScheduleChange, ScheduleKey};
use crate::{
    error::Result,
    i18n::{text, LocalizedContext},
    transcript::entries,
    Paths,
};

/// Lines of each log file that the log view shows.
const LOG_TAIL: usize = 200;
const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

pub(super) fn directory(paths: &Paths) -> PathBuf {
    paths.home.join("Library/LaunchAgents")
}

pub(super) fn read(paths: &Paths) -> Result<Vec<Schedule>> {
    let directory = directory(paths);
    let domain = format!("gui/{}", uid()?);
    let mut names: Vec<String> = entries(&directory)?
        .into_iter()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.ends_with(".plist"))
        .collect();
    names.sort();
    Ok(names
        .into_iter()
        .filter_map(|name| {
            let plist = plist(&directory.join(&name))?;
            is_scheduled(&plist).then(|| schedule(&directory, &domain, name, &plist))
        })
        .collect())
}

pub(super) fn change(directory: &Path, timer: &str, change: ScheduleChange) -> Result<()> {
    let file = directory.join(timer);
    fs::symlink_metadata(&file).localized_context(|| text::SCHEDULE_GONE)?;
    let plist = plist(&file).localized_context(|| text::SCHEDULE_GONE)?;
    let domain = format!("gui/{}", uid()?);
    let target = format!("{domain}/{}", label(&plist, timer));
    let file = file.to_string_lossy();
    match change {
        // `disable` and `enable` are kept across restarts, as systemd's are.
        ScheduleChange::Toggle if status(&target)?.loaded => {
            launchctl(&["disable", &target])?;
            launchctl(&["bootout", &domain, &file])?;
        }
        ScheduleChange::Toggle => {
            launchctl(&["enable", &target])?;
            launchctl(&["bootstrap", &domain, &file])?;
        }
        ScheduleChange::Run => {
            launchctl(&["kickstart", &target])?;
        }
    }
    Ok(())
}

/// The times live in the plist, which sheepdg does not edit.
pub(super) fn set_time() -> Result<()> {
    crate::ensure!(false, text::LAUNCHD_TIME.diagnostic());
    Ok(())
}

/// The last lines of the files the agent writes its output to.
pub(super) fn log(directory: &Path, timer: &str) -> Result<Vec<String>> {
    let plist = plist(&directory.join(timer)).localized_context(|| text::SCHEDULE_GONE)?;
    let mut lines = Vec::new();
    for key in ["StandardOutPath", "StandardErrorPath"] {
        let Some(path) = plist.get(key).and_then(Value::as_str) else {
            continue;
        };
        if let Ok(content) = fs::read_to_string(path) {
            lines.extend(
                content
                    .lines()
                    .map(|line| line.replace(char::is_control, " ")),
            );
        }
    }
    Ok(lines.split_off(lines.len().saturating_sub(LOG_TAIL)))
}

fn uid() -> Result<String> {
    let output = Command::new("id").arg("-u").output()?;
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// Reads a plist as JSON, with the `plutil` that macOS ships.
fn plist(file: &Path) -> Option<Value> {
    let output = Command::new("plutil")
        .args(["-convert", "json", "-o", "-"])
        .arg(file)
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| serde_json::from_slice(&output.stdout).ok())
        .flatten()
}

/// Only agents that start at set times or intervals are schedules. Agents
/// that run at login or stay up are left out, as on Linux.
fn is_scheduled(plist: &Value) -> bool {
    plist.get("StartCalendarInterval").is_some() || plist.get("StartInterval").is_some()
}

fn label(plist: &Value, timer: &str) -> String {
    plist.get("Label").and_then(Value::as_str).map_or_else(
        || timer.trim_end_matches(".plist").to_owned(),
        str::to_owned,
    )
}

fn schedule(directory: &Path, domain: &str, file: String, plist: &Value) -> Schedule {
    let name = label(plist, &file);
    let status = status(&format!("{domain}/{name}")).unwrap_or_default();
    let last_run_ms = log_files(plist)
        .filter_map(|path| fs::metadata(path).ok()?.modified().ok())
        .max()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .and_then(|time| i64::try_from(time.as_millis()).ok());
    Schedule {
        key: ScheduleKey {
            directory: directory.to_owned(),
            timer: file,
        },
        rule: rule(plist),
        enabled: Some(status.loaded),
        running: status.running,
        last_succeeded: status
            .exit
            .filter(|_| !status.running)
            .map(|code| code == 0),
        // A log file's last change is the closest record of a run.
        last_run_ms,
        // launchd does not report the next time, so it is left out.
        next_run_ms: None,
        folder: plist
            .get("WorkingDirectory")
            .and_then(Value::as_str)
            .map(str::to_owned),
        name,
    }
}

fn log_files(plist: &Value) -> impl Iterator<Item = PathBuf> + '_ {
    ["StandardOutPath", "StandardErrorPath"]
        .into_iter()
        .filter_map(|key| plist.get(key)?.as_str().map(PathBuf::from))
}

/// Describes the times the agent starts at, such as "Mon 07:00, every 3600s".
fn rule(plist: &Value) -> Option<String> {
    let intervals: Vec<&Value> = match plist.get("StartCalendarInterval") {
        Some(Value::Array(items)) => items.iter().collect(),
        Some(value @ Value::Object(_)) => vec![value],
        _ => Vec::new(),
    };
    let mut parts: Vec<String> = intervals
        .into_iter()
        .map(|interval| {
            let number = |key| interval.get(key).and_then(Value::as_i64);
            let weekday = number("Weekday")
                .and_then(|day| WEEKDAYS.get(usize::try_from(day % 7).ok()?).copied())
                .map(|day| format!("{day} "))
                .unwrap_or_default();
            let hour = number("Hour").map_or_else(|| "*".to_owned(), |hour| format!("{hour:02}"));
            let minute =
                number("Minute").map_or_else(|| "00".to_owned(), |min| format!("{min:02}"));
            format!("{weekday}{hour}:{minute}")
        })
        .collect();
    if let Some(seconds) = plist.get("StartInterval").and_then(Value::as_i64) {
        parts.push(format!("every {seconds}s"));
    }
    if parts.is_empty() && plist.get("RunAtLoad").and_then(Value::as_bool) == Some(true) {
        parts.push("at load".to_owned());
    }
    (!parts.is_empty()).then(|| parts.join(", "))
}

#[derive(Default)]
struct Status {
    loaded: bool,
    running: bool,
    exit: Option<i64>,
}

/// `launchctl print` fails for an agent that is not loaded.
fn status(target: &str) -> Result<Status> {
    let output = Command::new("launchctl").args(["print", target]).output()?;
    if !output.status.success() {
        return Ok(Status::default());
    }
    let report = String::from_utf8_lossy(&output.stdout);
    let mut status = Status {
        loaded: true,
        ..Status::default()
    };
    for line in report.lines().map(str::trim) {
        if let Some(state) = line.strip_prefix("state = ") {
            status.running = state == "running";
        } else if let Some(code) = line.strip_prefix("last exit code = ") {
            status.exit = code.parse().ok();
        }
    }
    Ok(status)
}

fn launchctl(args: &[&str]) -> Result<String> {
    let output = Command::new("launchctl").args(args).output()?;
    crate::ensure!(
        output.status.success(),
        text::launchctl_failed(String::from_utf8_lossy(&output.stderr).trim()).diagnostic()
    );
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn describes_calendar_and_interval_rules() {
        let plist = json!({
            "StartCalendarInterval": [
                {"Hour": 7, "Minute": 0},
                {"Weekday": 1, "Hour": 9}
            ],
            "StartInterval": 3600
        });
        assert_eq!(
            rule(&plist).as_deref(),
            Some("07:00, Mon 09:00, every 3600s")
        );
    }

    #[test]
    fn a_run_at_load_agent_has_that_rule_and_none_has_no_rule() {
        assert_eq!(
            rule(&json!({"RunAtLoad": true})).as_deref(),
            Some("at load")
        );
        assert_eq!(rule(&json!({"Label": "x"})), None);
    }

    #[test]
    fn label_falls_back_to_the_file_name() {
        assert_eq!(label(&json!({}), "local.job.plist"), "local.job");
        assert_eq!(label(&json!({"Label": "a"}), "b.plist"), "a");
    }
}
