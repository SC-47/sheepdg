//! The user's own systemd timers, such as a script that runs every morning.
//!
//! Only timers in `~/.config/systemd/user` are listed. Their unit files are
//! never edited: a changed time goes into a drop-in next to them.

use std::{
    collections::BTreeMap,
    fs, io,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    process::Command,
};

use serde_json::Value;

use crate::{
    error::Result,
    i18n::{text, LocalizedContext},
    transcript::entries,
    Paths,
};

/// macOS has no systemd: its user agents are read from launchd instead.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod launchd;

/// Journal messages about a service: it is starting, it started or finished,
/// it could not start, and it failed later on.
const STARTING: &str = "7d4958e842da4a758f6c1cdc7b36dcc5";
const STARTED: &str = "39f53479d3a045ac8e11786248231fbf";
const NOT_STARTED: &str = "be02cf6855d2428ba40df7e9d022f03d";
const FAILED: &str = "d9b373ed55a64feb8242e02dbe79a49c";
const LOG_LINES: &str = "200";
/// systemd reads drop-ins by name, and the last one wins.
const DROP_IN: &str = "zz-sheepdg.conf";

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ScheduleKey {
    /// The folder of the user's units.
    directory: PathBuf,
    timer: String,
}

#[derive(Debug)]
pub struct Schedule {
    pub key: ScheduleKey,
    pub name: String,
    pub rule: Option<String>,
    pub enabled: Option<bool>,
    pub running: bool,
    pub last_succeeded: Option<bool>,
    pub last_run_ms: Option<i64>,
    pub next_run_ms: Option<i64>,
    pub folder: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScheduleChange {
    Toggle,
    /// Starts the timer's service now.
    Run,
}

pub fn list(paths: &Paths) -> Result<Vec<Schedule>> {
    let mut schedules = read(paths).localized_context(|| text::READ_SCHEDULES)?;
    schedules.sort_by(|a, b| (&a.name, &a.key.timer).cmp(&(&b.name, &b.key.timer)));
    Ok(schedules)
}

pub fn change(key: &ScheduleKey, change: ScheduleChange) -> Result<()> {
    if cfg!(target_os = "macos") {
        return launchd::change(&key.directory, &key.timer, change)
            .localized_context(|| text::CHANGE_SCHEDULE);
    }
    apply(&key.directory, &key.timer, change).localized_context(|| text::CHANGE_SCHEDULE)
}

/// Changes when a timer runs. An empty time restores its original one.
pub fn set_time(key: &ScheduleKey, time: &str) -> Result<()> {
    if cfg!(target_os = "macos") {
        return launchd::set_time().localized_context(|| text::CHANGE_SCHEDULE);
    }
    write_time(&key.directory, &key.timer, time.trim()).localized_context(|| text::CHANGE_SCHEDULE)
}

/// The latest output of a timer's service.
pub fn log(key: &ScheduleKey) -> Result<Vec<String>> {
    if cfg!(target_os = "macos") {
        return launchd::log(&key.directory, &key.timer).localized_context(|| text::READ_SCHEDULES);
    }
    read_log(&key.timer).localized_context(|| text::READ_SCHEDULES)
}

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
            let mut properties = Properties::new();
            for (key, value) in unit.lines().filter_map(|line| line.split_once('=')) {
                // A timer has one line for each of its times.
                let known = properties.entry(key.to_owned()).or_default();
                known.push_str(value);
            }
            properties
        })
        .filter(|unit| unit.contains_key("Id"))
        .collect()
}

/// `None` also stands for the empty value systemd gives an unknown one.
fn field<'a>(unit: &'a Properties, key: &str) -> Option<&'a str> {
    unit.get(key)
        .map(String::as_str)
        .filter(|value| !value.is_empty())
}

fn show(units: &[&str]) -> Result<Option<Vec<Properties>>> {
    if units.is_empty() {
        return Ok(Some(Vec::new()));
    }
    let mut args = vec![
        "--user",
        "show",
        "--timestamp=unix",
        "--property=Id,Unit,Description,ActiveState,UnitFileState,TimersCalendar,TimersMonotonic,\
         LastTriggerUSec,NextElapseUSecRealtime,WorkingDirectory",
        "--",
    ];
    args.extend(units);
    Ok(output("systemctl", &args)?.map(|report| properties(&report)))
}

fn show_timer(name: &str) -> Result<Properties> {
    show(&[name])?
        .and_then(|mut units| units.pop())
        .localized_context(|| text::SCHEDULE_GONE)
}

fn read(paths: &Paths) -> Result<Vec<Schedule>> {
    if cfg!(target_os = "macos") {
        return launchd::read(paths);
    }
    let Some(directory) = directory(paths) else {
        return Ok(Vec::new());
    };
    let mut names: Vec<_> = entries(&directory)?
        .into_iter()
        .filter_map(|entry| entry.file_name().into_string().ok())
        // A template such as `backup@.timer` runs only under other names.
        .filter(|name| name.ends_with(".timer") && !name.ends_with("@.timer"))
        .collect();
    names.sort();
    let names: Vec<_> = names.iter().map(String::as_str).collect();
    let timers = show(&names)?.unwrap_or_default();
    let services: Vec<_> = timers
        .iter()
        .filter_map(|timer| field(timer, "Unit"))
        .collect();
    let services: BTreeMap<_, _> = show(&services)?
        .unwrap_or_default()
        .into_iter()
        .map(|unit| (unit["Id"].clone(), unit))
        .collect();
    Ok(timers
        .iter()
        .map(|timer| {
            let service = field(timer, "Unit").and_then(|name| services.get(name));
            let last = field(timer, "Unit").and_then(last_run);
            schedule(&directory, timer, service, last)
        })
        .collect())
}

/// A timer's times as in "{ OnCalendar=*-*-* 07:00:00 ; next_elapse=@1798153200 }".
fn triggers<'a>(timer: &'a Properties, key: &str) -> impl Iterator<Item = &'a str> {
    field(timer, key)
        .unwrap_or_default()
        .split("{ ")
        .filter_map(|trigger| trigger.split(" ; ").next())
        .filter(|trigger| !trigger.is_empty())
        .map(|trigger| trigger.strip_prefix("OnCalendar=").unwrap_or(trigger))
}

fn schedule(
    directory: &Path,
    timer: &Properties,
    service: Option<&Properties>,
    last: Option<Run>,
) -> Schedule {
    let time = |key| {
        let seconds: i64 = field(timer, key)?.strip_prefix('@')?.parse().ok()?;
        Some(seconds.checked_mul(1000)?).filter(|at| *at > 0)
    };
    let of_service = |key| service.and_then(|unit| field(unit, key));
    let id = timer["Id"].clone();
    let mut rule: Vec<_> = triggers(timer, "TimersMonotonic")
        .chain(triggers(timer, "TimersCalendar"))
        .collect();
    // systemd names the last one first.
    rule.reverse();
    let running = of_service("ActiveState").is_some_and(|state| state.starts_with("activ"));
    Schedule {
        name: of_service("Description").unwrap_or(&id).to_owned(),
        key: ScheduleKey {
            directory: directory.to_owned(),
            timer: id,
        },
        rule: (!rule.is_empty()).then(|| rule.join(", ")),
        enabled: field(timer, "ActiveState").map(|state| state == "active"),
        running,
        last_succeeded: last.filter(|_| !running).map(|run| run.succeeded),
        // The timer does not know of a run started by hand.
        last_run_ms: time("LastTriggerUSec").max(last.map(|run| run.started_ms)),
        next_run_ms: time("NextElapseUSecRealtime"),
        // "!" marks a folder that may be missing.
        folder: of_service("WorkingDirectory").map(|path| path.trim_start_matches('!').to_owned()),
    }
}

#[derive(Clone, Copy)]
struct Run {
    started_ms: i64,
    /// Also `false` if the computer or the service stopped before the end.
    succeeded: bool,
}

/// systemd forgets the last run at every start, but the journal keeps it.
fn last_run(service: &str) -> Option<Run> {
    let mut args: Vec<String> = ["--user", "--quiet", "--no-pager", "-o", "json", "-r"]
        .map(Into::into)
        .into();
    args.extend(["-n".into(), "3".into(), format!("USER_UNIT={service}")]);
    args.extend([STARTING, STARTED, NOT_STARTED, FAILED].map(|id| format!("MESSAGE_ID={id}")));
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    latest_run(&output("journalctl", &args).ok()??)
}

/// The latest run in journal entries that start with the newest.
fn latest_run(report: &str) -> Option<Run> {
    let entries: Vec<Value> = report
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    // A service that keeps running reports only that it started.
    let start = [STARTING, STARTED]
        .iter()
        .find_map(|id| entries.iter().find(|entry| entry["MESSAGE_ID"] == *id))?;
    let microseconds: i64 = start["__REALTIME_TIMESTAMP"].as_str()?.parse().ok()?;
    Some(Run {
        started_ms: microseconds / 1000,
        succeeded: entries.first()?["JOB_RESULT"] == "done",
    })
}

fn service(timer: &str) -> Result<String> {
    field(&show_timer(timer)?, "Unit")
        .map(str::to_owned)
        .localized_context(|| text::SCHEDULE_GONE)
}

fn is_active(timer: &Properties) -> bool {
    field(timer, "ActiveState") == Some("active")
}

/// Stops a timer and keeps it from starting again. `disable` also removes unit
/// files that are links, such as into a project, which would take the timer out
/// of the list, so those are put back.
fn pause(directory: &Path, timer: &str) -> Result<()> {
    let links: Vec<_> = entries(directory)?
        .into_iter()
        .filter_map(|entry| Some((fs::read_link(entry.path()).ok()?, entry.path())))
        .collect();
    // systemd marks a timer that loses its file while active as failed.
    systemctl(&["stop", "--", timer])?;
    let disabled = systemctl(&["disable", "--", timer]);
    for (target, link) in links {
        if fs::symlink_metadata(&link).is_err() {
            symlink(target, link)?;
        }
    }
    systemctl(&["daemon-reload"])?;
    disabled.map(drop)
}

fn apply(directory: &Path, timer: &str, change: ScheduleChange) -> Result<()> {
    let file = directory.join(timer);
    fs::symlink_metadata(&file).localized_context(|| text::SCHEDULE_GONE)?;
    match change {
        ScheduleChange::Toggle if is_active(&show_timer(timer)?) => pause(directory, timer)?,
        ScheduleChange::Toggle => {
            systemctl(&["enable", "--now", "--", timer])?;
            crate::ensure!(
                field(&show_timer(timer)?, "UnitFileState") == Some("enabled"),
                text::SCHEDULE_UNTIL_RESTART.diagnostic()
            );
        }
        ScheduleChange::Run => {
            systemctl(&["start", "--no-block", "--", &service(timer)?])?;
        }
    }
    Ok(())
}

/// Splits times as the list shows them, such as "07:00, 19:00". `None` if
/// systemd would take them differently: "07:00,19:00" is 07:00 and 07:19 to it,
/// and "Mon, Wed 09:00" is every Monday at midnight and Wednesday at nine.
fn times(input: &str) -> Option<Vec<&str>> {
    let times: Vec<_> = input.split(", ").collect();
    let clear = |time: &str| {
        let after_hour = time.split_once(':').map_or("", |(_, rest)| rest);
        let hours_listed = after_hour
            .split_once(',')
            .is_some_and(|(_, next)| next.contains(':'));
        // Only the full form that systemd itself shows has a date.
        (time.contains('-') || !hours_listed) && (times.len() == 1 || time.contains(':'))
    };
    times.iter().all(|time| clear(time)).then_some(times)
}

/// Sets the time in a drop-in, or restores the unit file's own time when empty.
fn write_time(directory: &Path, timer: &str, time: &str) -> Result<()> {
    let folder = directory.join(format!("{timer}.d"));
    let file = folder.join(DROP_IN);
    if time.is_empty() {
        match fs::remove_file(&file) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
            _ => {}
        }
        // Fails, as it should, when the folder has other drop-ins.
        let _ = fs::remove_dir(&folder);
    } else {
        // The empty value below also drops triggers such as `OnBootSec`.
        crate::ensure!(
            triggers(&show_timer(timer)?, "TimersMonotonic")
                .next()
                .is_none(),
            text::SCHEDULE_OTHER_TRIGGERS.diagnostic()
        );
        let times = times(time)
            .filter(|times| {
                !time.contains(char::is_control)
                    && output(
                        "systemd-analyze",
                        &[&["calendar", "--"], &times[..]].concat(),
                    )
                    .is_ok_and(|report| {
                        report.is_some_and(|report| !report.contains("Next elapse: never"))
                    })
            })
            .localized_context(|| text::invalid_schedule_time(time))?;
        fs::create_dir_all(&folder)?;
        let times = times.join("\nOnCalendar=");
        fs::write(&file, format!("[Timer]\nOnCalendar=\nOnCalendar={times}\n"))?;
    }
    systemctl(&["daemon-reload"])?;
    if is_active(&show_timer(timer)?) {
        systemctl(&["restart", "--", timer])?;
    }
    Ok(())
}

fn read_log(timer: &str) -> Result<Vec<String>> {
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
             TimersCalendar={ OnCalendar=Mon 09:00 ; next_elapse=@300 }\n\
             TimersCalendar={ OnCalendar=*-*-* 07:00:00 Asia/Taipei ; next_elapse=@200 }\n\
             TimersMonotonic={ OnBootUSec=5min ; next_elapse=0 }\n\
             LastTriggerUSec=@100\nNextElapseUSecRealtime=@200\n\n\
             Id=digest.service\nDescription=Digest\nActiveState=failed\nWorkingDirectory=!/work\n",
        );
        let failed = Run {
            started_ms: 150_000,
            succeeded: false,
        };
        let row = schedule(
            Path::new("/units"),
            &units[0],
            Some(&units[1]),
            Some(failed),
        );
        assert_eq!(row.name, "Digest");
        assert_eq!(
            row.rule.as_deref(),
            Some("*-*-* 07:00:00 Asia/Taipei, Mon 09:00, OnBootUSec=5min")
        );
        assert_eq!((row.enabled, row.running), (Some(true), false));
        assert_eq!(row.last_succeeded, Some(false));
        assert_eq!(
            (row.last_run_ms, row.next_run_ms),
            (Some(150_000), Some(200_000))
        );
        assert_eq!(row.folder.as_deref(), Some("/work"));

        let paused = properties("Id=digest.timer\nActiveState=inactive\nNextElapseUSecRealtime=\n");
        let row = schedule(Path::new("/units"), &paused[0], None, None);
        assert_eq!((row.enabled, row.next_run_ms), (Some(false), None));
        assert_eq!((row.name.as_str(), row.rule), ("digest.timer", None));
    }

    #[test]
    fn the_latest_run_succeeded_only_if_its_last_message_says_so() {
        let run = |messages: &[(&str, Option<&str>, i64)]| {
            let report: Vec<_> = messages
                .iter()
                .map(|(id, result, at)| {
                    serde_json::json!({"MESSAGE_ID":id, "JOB_RESULT":result,
                        "__REALTIME_TIMESTAMP":format!("{at}000")})
                    .to_string()
                })
                .collect();
            latest_run(&report.join("\n")).map(|run| (run.started_ms, run.succeeded))
        };
        let done = Some("done");
        assert_eq!(run(&[]), None);
        assert_eq!(
            run(&[(STARTED, done, 9), (STARTING, None, 7)]),
            Some((7, true))
        );
        assert_eq!(
            run(&[
                (NOT_STARTED, Some("failed"), 9),
                (FAILED, None, 8),
                (STARTING, None, 7),
            ]),
            Some((7, false))
        );
        // The computer went down while it ran.
        assert_eq!(
            run(&[(STARTING, None, 7), (STARTED, done, 5), (STARTING, None, 3)]),
            Some((7, false))
        );
        // A service that is not `Type=oneshot` fails after it started.
        assert_eq!(
            run(&[(FAILED, None, 9), (STARTED, done, 7)]),
            Some((7, false))
        );
    }

    #[test]
    fn times_that_systemd_takes_differently_are_refused() {
        for (input, expected) in [
            ("07:30", Some(vec!["07:30"])),
            ("daily", Some(vec!["daily"])),
            ("*:00,30", Some(vec!["*:00,30"])),
            ("07:00, 19:00", Some(vec!["07:00", "19:00"])),
            ("*-*-* 07:00,30:00", Some(vec!["*-*-* 07:00,30:00"])),
            ("07:00,19:00", None),
            ("Mon..Fri 07:00,19:00", None),
            ("Mon, Wed 09:00", None),
        ] {
            assert_eq!(times(input), expected, "{input}");
        }
    }

    #[test]
    fn the_page_shows_runs_and_reschedules_a_timer() {
        use crate::{
            tui::{Action, App},
            Catalog, Language, State,
        };
        use crossterm::event::KeyCode::{Backspace, Char, Enter};
        use ratatui::{backend::TestBackend, Terminal};

        let units = properties(
            "Id=digest.timer\nActiveState=active\n\
             TimersCalendar={ OnCalendar=07:00 ; next_elapse=@200 }\n",
        );
        let row = schedule(Path::new("/units"), &units[0], None, None);
        let key = row.key.clone();
        let home = PathBuf::from("/fixture");
        let paths = Paths::new(home.clone(), &home, &home);
        let catalog = Catalog::new(&paths, State::default(), vec![], vec![]);
        let mut app = App::new(catalog, home);
        app.key(Char('g'));
        assert_eq!(app.key(Char('s')), Some(Action::RefreshSchedules));
        app.update_schedules(vec![row]);

        // Looking at the time without a change writes nothing.
        for press in [Enter, Char('3'), Enter] {
            assert_eq!(app.key(press), None);
        }

        app.key(Enter);
        let run = Action::ChangeSchedule(key.clone(), ScheduleChange::Run);
        assert_eq!(app.key(Char('2')), Some(run));
        app.key(Enter);
        assert_eq!(app.key(Char('4')), Some(Action::ScheduleLog(key.clone())));

        // The input starts with the current time.
        for press in [Enter, Char('3'), Backspace, Char('5')] {
            assert_eq!(app.key(press), None);
        }
        let row_key = key.clone();
        let time = Action::SetScheduleTime(key, "07:05".into());
        assert_eq!(app.key(Enter), Some(time));
        for (language, details) in [
            (Language::English, "Rule  07:00"),
            (Language::TraditionalChinese, "規則  07:00"),
        ] {
            language.show();
            let mut terminal = Terminal::new(TestBackend::new(70, 24)).unwrap();
            terminal.draw(|frame| app.draw(frame)).unwrap();
            // A wide character is followed by an empty cell.
            let screen = terminal.backend().to_string().replace(' ', "");
            assert!(screen.contains(&details.replace(' ', "")), "{screen}");
        }
        app.key(Enter);
        let pause = Action::ChangeSchedule(row_key, ScheduleChange::Toggle);
        assert_eq!(app.key(Char('1')), Some(pause));
    }
}
