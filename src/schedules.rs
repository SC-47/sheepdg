//! Read app-owned schedules and apply targeted changes to their backing files.

mod systemd;

use std::{
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

use rusqlite::{params, Connection, OpenFlags};
use serde_json::Value;

use crate::{
    error::{Error, Result},
    i18n::{text, LocalizedContext},
    now_ms, Agent, Paths,
};

const CLAUDE_TASKS_FILE: &str = "scheduled-tasks.json";
const MILLISECOND_EPOCH: i64 = 100_000_000_000;

#[derive(Clone, Debug, Eq, PartialEq)]
enum Source {
    Claude(PathBuf),
    Codex(PathBuf),
    /// The folder of the user's systemd units.
    Systemd(PathBuf),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ScheduleKey {
    source: Source,
    id: String,
}

impl ScheduleKey {
    /// `None` for a systemd timer, which does not belong to an agent.
    pub fn agent(&self) -> Option<Agent> {
        match self.source {
            Source::Claude(_) => Some(Agent::Claude),
            Source::Codex(_) => Some(Agent::Codex),
            Source::Systemd(_) => None,
        }
    }
}

#[derive(Debug)]
pub struct Schedule {
    pub key: ScheduleKey,
    pub name: String,
    pub rule: Option<String>,
    pub enabled: Option<bool>,
    pub running: bool,
    /// Known only for systemd timers.
    pub last_succeeded: Option<bool>,
    pub last_run_ms: Option<i64>,
    pub next_run_ms: Option<i64>,
    pub cwds: Vec<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScheduleChange {
    Toggle,
    Delete,
    /// Starts a systemd timer's service now.
    Run,
}

/// Return rows from readable sources along with any source errors.
pub fn list(paths: &Paths) -> (Vec<Schedule>, Vec<Error>) {
    let mut schedules = Vec::new();
    let mut errors = Vec::new();
    let claude = paths.home.join(if cfg!(target_os = "macos") {
        "Library/Application Support/Claude"
    } else {
        ".config/Claude"
    });
    for root in ["claude-code-sessions", "local-agent-mode-sessions"] {
        for profile in directories(&claude.join(root), &mut errors) {
            for workspace in directories(&profile, &mut errors) {
                let path = workspace.join(CLAUDE_TASKS_FILE);
                match read_claude(&path).localized_context(|| text::READ_CLAUDE_SCHEDULES) {
                    Ok(rows) => schedules.extend(rows),
                    Err(error) => errors.push(error),
                }
            }
        }
    }
    let codex = paths.codex_home.join("sqlite/codex.db");
    match read_codex(&codex).localized_context(|| text::READ_CODEX_SCHEDULES) {
        Ok(rows) => schedules.extend(rows),
        Err(error) => errors.push(error),
    }
    match systemd::read(paths).localized_context(|| text::READ_SYSTEM_SCHEDULES) {
        Ok(rows) => schedules.extend(rows),
        Err(error) => errors.push(error),
    }
    schedules.sort_by(|a, b| {
        (&a.key.agent(), &a.name, &a.key.id).cmp(&(&b.key.agent(), &b.name, &b.key.id))
    });
    (schedules, errors)
}

pub fn change(key: &ScheduleKey, change: ScheduleChange) -> Result<()> {
    match &key.source {
        Source::Claude(path) => {
            change_claude(path, &key.id, change).localized_context(|| text::CHANGE_CLAUDE_SCHEDULE)
        }
        Source::Codex(path) => {
            change_codex(path, &key.id, change).localized_context(|| text::CHANGE_CODEX_SCHEDULE)
        }
        Source::Systemd(folder) => systemd::change(folder, &key.id, change)
            .localized_context(|| text::CHANGE_SYSTEM_SCHEDULE),
    }
}

/// Changes when a systemd timer runs. An empty time restores its original one.
pub fn set_time(key: &ScheduleKey, time: &str) -> Result<()> {
    match &key.source {
        Source::Systemd(folder) => systemd::set_time(folder, &key.id, time.trim())
            .localized_context(|| text::CHANGE_SYSTEM_SCHEDULE),
        _ => crate::bail!(text::SCHEDULE_NOT_RUNNABLE.diagnostic()),
    }
}

/// The latest output of a systemd timer's service.
pub fn log(key: &ScheduleKey) -> Result<Vec<String>> {
    match &key.source {
        Source::Systemd(_) => {
            systemd::log(&key.id).localized_context(|| text::READ_SYSTEM_SCHEDULES)
        }
        _ => Ok(Vec::new()),
    }
}

fn directories(path: &Path, errors: &mut Vec<Error>) -> Vec<PathBuf> {
    let read = || -> io::Result<Vec<PathBuf>> {
        let entries = match fs::read_dir(path) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        let mut paths = Vec::new();
        for entry in entries {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                paths.push(entry.path());
            }
        }
        paths.sort();
        Ok(paths)
    };
    read()
        .localized_context(|| text::READ_CLAUDE_SCHEDULES)
        .unwrap_or_else(|error| {
            errors.push(error);
            Vec::new()
        })
}

fn read_claude(path: &Path) -> Result<Vec<Schedule>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() => {}
        Ok(_) => return Ok(Vec::new()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    }
    let document: Value = serde_json::from_slice(&fs::read(path)?)?;
    let tasks = document["scheduledTasks"]
        .as_array()
        .localized_context(|| text::INVALID_CLAUDE_SCHEDULES)?;
    Ok(tasks
        .iter()
        .filter_map(|task| {
            let id = nonempty(task["id"].as_str())?;
            Some(Schedule {
                key: ScheduleKey {
                    source: Source::Claude(path.to_owned()),
                    id: id.to_owned(),
                },
                name: nonempty(task["displayName"].as_str())
                    .unwrap_or(id)
                    .to_owned(),
                rule: nonempty(task["cronExpression"].as_str()).map(str::to_owned),
                enabled: task["enabled"].as_bool(),
                last_run_ms: json_timestamp(&task["lastRunAt"]),
                next_run_ms: json_timestamp(&task["nextRunAt"]),
                running: false,
                last_succeeded: None,
                cwds: nonempty(task["cwd"].as_str())
                    .map(str::to_owned)
                    .into_iter()
                    .collect(),
            })
        })
        .collect())
}

fn change_claude(path: &Path, id: &str, change: ScheduleChange) -> Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    crate::ensure!(
        metadata.is_file(),
        text::INVALID_CLAUDE_SCHEDULES.diagnostic()
    );
    let original = fs::read(path)?;
    let mut document: Value = serde_json::from_slice(&original)?;
    let tasks = document
        .get_mut("scheduledTasks")
        .and_then(Value::as_array_mut)
        .localized_context(|| text::INVALID_CLAUDE_SCHEDULES)?;
    let mut matches = tasks
        .iter()
        .enumerate()
        .filter(|(_, task)| task["id"].as_str() == Some(id));
    let (index, task) = matches.next().localized_context(|| text::SCHEDULE_GONE)?;
    crate::ensure!(
        matches.next().is_none(),
        text::AMBIGUOUS_SCHEDULE.diagnostic()
    );
    match change {
        ScheduleChange::Toggle => {
            let enabled = task["enabled"]
                .as_bool()
                .localized_context(|| text::UNKNOWN_SCHEDULE_STATUS)?;
            tasks[index]["enabled"] = Value::Bool(!enabled);
        }
        ScheduleChange::Run => crate::bail!(text::SCHEDULE_NOT_RUNNABLE.diagnostic()),
        ScheduleChange::Delete => {
            tasks.remove(index);
        }
    }
    let parent = path
        .parent()
        .localized_context(|| text::INVALID_CLAUDE_SCHEDULES)?;
    let output = tempfile::NamedTempFile::new_in(parent)?;
    serde_json::to_writer_pretty(output.as_file(), &document)?;
    output.as_file().set_permissions(metadata.permissions())?;
    output.as_file().sync_all()?;
    // Claude does not share a lock with us. Check for edits made while staging
    // the replacement and let the user retry against the newer document.
    crate::ensure!(
        fs::symlink_metadata(path)?.is_file() && fs::read(path)? == original,
        text::SCHEDULE_CHANGED.diagnostic()
    );
    output.persist(path)?;
    Ok(())
}

fn read_codex(path: &Path) -> Result<Vec<Schedule>> {
    match fs::metadata(path) {
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    }
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.busy_timeout(Duration::ZERO)?;
    let columns = db
        .prepare("PRAGMA table_info(automations)")?
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if columns.is_empty() {
        return Ok(Vec::new());
    }
    let optional = [
        "name",
        "status",
        "last_run_at",
        "next_run_at",
        "cwds",
        "rrule",
    ]
    .map(|name| {
        if columns.iter().any(|column| column == name) {
            name
        } else {
            "NULL"
        }
    });
    let mut query = db.prepare(&format!(
        "SELECT id, {} FROM automations",
        optional.join(", ")
    ))?;
    let mut rows = query.query([])?;
    let mut schedules = Vec::new();
    while let Some(row) = rows.next()? {
        let Ok(id) = row.get::<_, String>(0) else {
            continue;
        };
        if id.trim().is_empty() {
            continue;
        }
        let string = |index| {
            row.get::<_, String>(index)
                .ok()
                .filter(|value| !value.trim().is_empty())
        };
        let timestamp = |index| row.get::<_, i64>(index).ok().and_then(epoch_ms);
        let enabled = match string(2).as_deref() {
            Some("ACTIVE") => Some(true),
            Some("PAUSED") => Some(false),
            _ => None,
        };
        let cwds = string(5)
            .and_then(|raw| serde_json::from_str::<Vec<Value>>(&raw).ok())
            .unwrap_or_default()
            .into_iter()
            .filter_map(|value| nonempty(value.as_str()).map(str::to_owned))
            .collect();
        schedules.push(Schedule {
            name: string(1).unwrap_or_else(|| id.clone()),
            key: ScheduleKey {
                source: Source::Codex(path.to_owned()),
                id,
            },
            rule: string(6),
            enabled,
            last_run_ms: timestamp(3),
            next_run_ms: timestamp(4),
            running: false,
            last_succeeded: None,
            cwds,
        });
    }
    Ok(schedules)
}

fn change_codex(path: &Path, id: &str, change: ScheduleChange) -> Result<()> {
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    db.busy_timeout(Duration::from_millis(400))?;
    match change {
        ScheduleChange::Toggle => {
            // Preserve the timestamp unit already in use for this row.
            let changed = db.execute(
                "UPDATE automations
                 SET status = CASE status WHEN 'ACTIVE' THEN 'PAUSED' ELSE 'ACTIVE' END,
                     updated_at = CASE
                         WHEN COALESCE(NULLIF(updated_at, 0), NULLIF(created_at, 0), ?2)
                              BETWEEN -?3 + 1 AND ?3 - 1
                         THEN ?2 / 1000 ELSE ?2 END
                 WHERE id = ?1 AND status IN ('ACTIVE', 'PAUSED')",
                params![id, now_ms(), MILLISECOND_EPOCH],
            )?;
            crate::ensure!(changed == 1, text::SCHEDULE_NOT_TOGGLED.diagnostic());
        }
        ScheduleChange::Run => crate::bail!(text::SCHEDULE_NOT_RUNNABLE.diagnostic()),
        ScheduleChange::Delete => {
            // Keep the run history even in schemas that declare a cascading FK.
            db.pragma_update(None, "foreign_keys", false)?;
            let changed = db.execute("DELETE FROM automations WHERE id = ?", [id])?;
            crate::ensure!(changed == 1, text::SCHEDULE_GONE.diagnostic());
        }
    }
    Ok(())
}

fn nonempty(value: Option<&str>) -> Option<&str> {
    value.filter(|value| !value.trim().is_empty())
}

fn json_timestamp(value: &Value) -> Option<i64> {
    if let Some(number) = value.as_i64() {
        return epoch_ms(number);
    }
    chrono::DateTime::parse_from_rfc3339(value.as_str()?)
        .ok()
        .map(|time| time.timestamp_millis())
}

fn epoch_ms(value: i64) -> Option<i64> {
    match value {
        0 => None,
        value if value.unsigned_abs() < MILLISECOND_EPOCH as u64 => Some(value * 1000),
        value => Some(value),
    }
}
