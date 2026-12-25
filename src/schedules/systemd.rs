//! The user's own systemd timers, such as a script that runs every morning.
//!
//! Only timers in `~/.config/systemd/user` are listed. Their unit files are
//! never edited: a changed time goes into a drop-in next to them.

use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    process::Command,
};

use serde_json::Value;

use super::{Schedule, ScheduleChange, ScheduleKey, Source};
use crate::{
    error::Result,
    i18n::{text, LocalizedContext},
    source::entries,
    Paths,
};

const FINISHED: &str = "MESSAGE_ID=39f53479d3a045ac8e11786248231fbf";
const FAILED: &str = "MESSAGE_ID=be02cf6855d2428ba40df7e9d022f03d";
const LOG_LINES: &str = "200";

fn directory(paths: &Paths) -> Option<PathBuf> {
    // The user's configuration directory, which also holds sheepdg's.
    let config = paths.config_file.parent()?.parent()?;
    Some(config.join("systemd/user"))
}

/// Runs a systemd command. `None` means it is not installed.
fn output(program: &str, args: &[&str]) -> Result<Option<String>> {
    let output = match Command::new(program).args(args).output() {
        Ok(output) => output,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    crate::ensure!(
        output.status.success(),
        text::systemd_failed(String::from_utf8_lossy(&output.stderr).trim()).diagnostic()
    );
    Ok(Some(String::from_utf8_lossy(&output.stdout).into_owned()))
}

fn systemctl(args: &[&str]) -> Result<String> {
    let args: Vec<_> = ["--user"].iter().chain(args).copied().collect();
    output("systemctl", &args)?.localized_context(|| text::NO_SYSTEMD)
}

type Properties = BTreeMap<String, String>;

fn properties(report: &str) -> Vec<Properties> {
    report
        .split("\n\n")
        .map(|unit| {
            unit.lines()
                .filter_map(|line| line.split_once('='))
                .map(|(key, value)| (key.to_owned(), value.to_owned()))
                .collect()
        })
        .filter(|unit: &Properties| unit.contains_key("Id"))
        .collect()
}

fn show(units: &[String]) -> Result<Option<Vec<Properties>>> {
    let mut args = vec![
        "--user",
        "show",
        "--timestamp=unix",
        "--property=Id,Unit,Description,ActiveState,TimersCalendar,TimersMonotonic,\
         LastTriggerUSec,NextElapseUSecRealtime,WorkingDirectory",
        "--",
    ];
    args.extend(units.iter().map(String::as_str));
    Ok(output("systemctl", &args)?.map(|report| properties(&report)))
}

pub(super) fn read(paths: &Paths) -> Result<Vec<Schedule>> {
    let Some(directory) = directory(paths) else {
        return Ok(Vec::new());
    };
    let mut names: Vec<_> = entries(&directory)?
        .into_iter()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.ends_with(".timer"))
        .collect();
    names.sort();
    if names.is_empty() {
        return Ok(Vec::new());
    }
    let Some(timers) = show(&names)? else {
        return Ok(Vec::new());
    };
    let services: Vec<_> = timers
        .iter()
        .filter_map(|timer| timer.get("Unit").cloned())
        .collect();
    let services: BTreeMap<_, _> = show(&services)?
        .unwrap_or_default()
        .into_iter()
        .map(|unit| (unit["Id"].clone(), unit))
        .collect();
    Ok(timers
        .iter()
        .map(|timer| {
            let service = timer.get("Unit").and_then(|name| services.get(name));
            let last = timer.get("Unit").and_then(|name| last_result(name));
            schedule(&directory, timer, service, last)
        })
        .collect())
}

fn schedule(
    directory: &Path,
    timer: &Properties,
    service: Option<&Properties>,
    last_succeeded: Option<bool>,
) -> Schedule {
    let field = |unit: Option<&Properties>, key: &str| {
        unit.and_then(|unit| unit.get(key))
            .filter(|value| !value.is_empty())
            .cloned()
    };
    let time = |key| {
        let seconds: i64 = field(Some(timer), key)?.strip_prefix('@')?.parse().ok()?;
        Some(seconds.checked_mul(1000)?).filter(|at| *at > 0)
    };
    let id = timer["Id"].clone();
    Schedule {
        name: field(service, "Description").unwrap_or_else(|| id.clone()),
        key: ScheduleKey {
            source: Source::Systemd(directory.to_owned()),
            id,
        },
        rule: field(Some(timer), "TimersCalendar")
            .or_else(|| field(Some(timer), "TimersMonotonic"))
            .map(|rules| {
                // "{ OnCalendar=*-*-* 07:00:00 ; next_elapse=@1798153200 }"
                rules
                    .split("{ ")
                    .filter_map(|rule| rule.split(" ; ").next())
                    .filter(|rule| !rule.is_empty())
                    .map(|rule| rule.strip_prefix("OnCalendar=").unwrap_or(rule))
                    .collect::<Vec<_>>()
                    .join(", ")
            }),
        enabled: field(Some(timer), "ActiveState").map(|state| state == "active"),
        running: field(service, "ActiveState")
            .is_some_and(|state| matches!(state.as_str(), "active" | "activating")),
        last_succeeded,
        last_run_ms: time("LastTriggerUSec"),
        next_run_ms: time("NextElapseUSecRealtime"),
        cwds: field(service, "WorkingDirectory")
            // "!" marks a folder that may be missing.
            .map(|path| path.trim_start_matches('!').to_owned())
            .into_iter()
            .collect(),
    }
}

/// systemd forgets results at every start, but the journal keeps them.
fn last_result(service: &str) -> Option<bool> {
    let unit = format!("USER_UNIT={service}");
    let report = output(
        "journalctl",
        &[
            "--user",
            "--quiet",
            "--no-pager",
            "-n",
            "1",
            "-o",
            "json",
            &unit,
            FINISHED,
            "+",
            &unit,
            FAILED,
        ],
    )
    .ok()??;
    let entry: Value = serde_json::from_str(report.lines().next()?).ok()?;
    Some(entry["JOB_RESULT"] == "done")
}

fn service(timer: &str) -> Result<String> {
    show(&[timer.to_owned()])?
        .into_iter()
        .flatten()
        .find_map(|unit| unit.get("Unit").cloned())
        .localized_context(|| text::SCHEDULE_GONE)
}

fn active(timer: &str) -> Result<bool> {
    Ok(show(&[timer.to_owned()])?
        .into_iter()
        .flatten()
        .any(|unit| {
            unit.get("ActiveState")
                .is_some_and(|state| state == "active")
        }))
}

pub(super) fn change(directory: &Path, timer: &str, change: ScheduleChange) -> Result<()> {
    let file = directory.join(timer);
    fs::symlink_metadata(&file).localized_context(|| text::SCHEDULE_GONE)?;
    match change {
        ScheduleChange::Toggle if active(timer)? => {
            // `disable` also removes a unit file that is a link into a project,
            // which would take the timer out of the list. Link it again.
            let target = fs::read_link(&file).ok();
            systemctl(&["disable", "--now", "--", timer])?;
            if let Some(target) = target.filter(|_| fs::symlink_metadata(&file).is_err()) {
                let target = directory.join(target);
                systemctl(&["link", "--", &target.to_string_lossy()])?;
            }
        }
        ScheduleChange::Toggle => drop(systemctl(&["enable", "--now", "--", timer])?),
        ScheduleChange::Run => {
            systemctl(&["start", "--no-block", "--", &service(timer)?])?;
        }
        ScheduleChange::Delete => crate::bail!(text::SYSTEM_SCHEDULE_DELETE.diagnostic()),
    }
    Ok(())
}

/// Sets the time in a drop-in, or restores the unit file's own time when empty.
/// Several times are separated by a comma and a space, as the list shows them.
pub(super) fn set_time(directory: &Path, timer: &str, time: &str) -> Result<()> {
    let time = time.trim();
    let folder = directory.join(format!("{timer}.d"));
    let file = folder.join("sheepdg.conf");
    if time.is_empty() {
        match fs::remove_file(&file) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
            _ => {}
        }
        // Fails, as it should, when the folder has other drop-ins.
        let _ = fs::remove_dir(&folder);
    } else {
        let times: Vec<_> = time.split(", ").collect();
        crate::ensure!(
            !time.contains(char::is_control)
                && output(
                    "systemd-analyze",
                    &[&["calendar", "--"], &times[..]].concat()
                )
                .is_ok_and(|report| report.is_some()),
            text::invalid_schedule_time(time).diagnostic()
        );
        fs::create_dir_all(&folder)?;
        // An empty value drops the times from the unit file.
        let times = times.join("\nOnCalendar=");
        fs::write(&file, format!("[Timer]\nOnCalendar=\nOnCalendar={times}\n"))?;
    }
    systemctl(&["daemon-reload"])?;
    if active(timer)? {
        systemctl(&["restart", "--", timer])?;
    }
    Ok(())
}

pub(super) fn log(timer: &str) -> Result<Vec<String>> {
    let service = service(timer)?;
    let report = output(
        "journalctl",
        &[
            "--user",
            "--quiet",
            "--no-pager",
            "-n",
            LOG_LINES,
            "-o",
            "cat",
            "-u",
            &service,
        ],
    )?;
    Ok(report
        .unwrap_or_default()
        .lines()
        .map(|line| line.replace(char::is_control, " "))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_timer_and_service_properties() {
        let units = properties(
            "Id=digest.timer\nUnit=digest.service\nActiveState=active\n\
             TimersCalendar={ OnCalendar=*-*-* 07:00:00 Asia/Taipei ; next_elapse=@200 } { OnCalendar=Mon 09:00 ; next_elapse=@300 }\n\
             LastTriggerUSec=@100\nNextElapseUSecRealtime=@200\n\n\
             Id=digest.service\nDescription=Digest\nActiveState=activating\nWorkingDirectory=!/work\n",
        );
        let row = schedule(Path::new("/units"), &units[0], Some(&units[1]), Some(false));
        assert_eq!(row.name, "Digest");
        assert_eq!(
            row.rule.as_deref(),
            Some("*-*-* 07:00:00 Asia/Taipei, Mon 09:00")
        );
        assert_eq!((row.enabled, row.running), (Some(true), true));
        assert_eq!(row.last_succeeded, Some(false));
        assert_eq!(
            (row.last_run_ms, row.next_run_ms),
            (Some(100_000), Some(200_000))
        );
        assert_eq!(row.cwds, ["/work"]);

        let paused = properties("Id=digest.timer\nActiveState=inactive\nNextElapseUSecRealtime=\n");
        let row = schedule(Path::new("/units"), &paused[0], None, None);
        assert_eq!((row.enabled, row.next_run_ms), (Some(false), None));
        assert_eq!(row.name, "digest.timer");
    }

    #[test]
    fn the_menu_runs_and_reschedules_a_timer_but_never_deletes_it() {
        use crate::{
            tui::{Action, App},
            Catalog, State,
        };
        use crossterm::event::KeyCode::{Backspace, Char, Enter, Esc};

        let units = properties(
            "Id=digest.timer\nActiveState=active\n\
             TimersCalendar={ OnCalendar=07:00 ; next_elapse=@200 }\n",
        );
        let row = schedule(Path::new("/units"), &units[0], None, Some(true));
        let key = row.key.clone();
        let home = PathBuf::from("/fixture");
        let paths = Paths::new(home.clone(), &home, &home);
        let catalog = Catalog::new(&paths, State::default(), vec![], vec![]);
        let mut app = App::new(catalog, home);
        app.key(Char('g'));
        assert_eq!(app.key(Char('s')), Some(Action::RefreshSchedules));
        app.update_schedules(vec![row]);

        app.key(Enter);
        let run = Action::ChangeSchedule(key.clone(), ScheduleChange::Run);
        assert_eq!(app.key(Char('2')), Some(run));
        app.key(Enter);
        assert_eq!(app.key(Char('4')), Some(Action::ScheduleLog(key.clone())));

        // The input starts with the current time.
        for press in [Enter, Char('3'), Backspace, Char('5')] {
            assert_eq!(app.key(press), None);
        }
        let time = Action::SetScheduleTime(key, "07:05".into());
        assert_eq!(app.key(Enter), Some(time));

        for press in [Esc, Char('d'), Char('d'), Char('1')] {
            let action = app.key(press);
            assert!(!matches!(action, Some(Action::ChangeSchedule(..))));
        }
    }
}
