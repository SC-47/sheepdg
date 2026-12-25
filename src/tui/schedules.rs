//! The page with the user's systemd timers.

use crossterm::event::KeyCode;
use ratatui::{
    layout::{Constraint, Layout, Rect},
    style::Stylize,
    text::Line,
    widgets::{ListItem, Paragraph, Wrap},
    Frame,
};

use super::{keys::Shortcut, menu::Menu, page::Page, screen, Action, App};
use crate::{
    i18n::text,
    schedules::{Schedule, ScheduleChange, ScheduleKey},
};

#[derive(Default)]
pub(super) struct ScheduleRows {
    rows: Vec<Schedule>,
    /// The timer whose latest log is shown in place of its details.
    log: Option<(ScheduleKey, Vec<String>)>,
}

impl App {
    pub fn update_schedules(&mut self, rows: Vec<Schedule>) {
        let previous = self.schedules.rows.get(self.page_row());
        if let Some(row) = previous.and_then(|old| rows.iter().position(|new| new.key == old.key)) {
            self.page_list.select(Some(row));
        }
        self.schedules.rows = rows;
    }

    pub fn show_schedule_log(&mut self, key: ScheduleKey, lines: Vec<String>) {
        self.schedules.log = Some((key, lines));
    }
}

pub(super) struct Schedules;

impl Page for Schedules {
    fn len(&self, app: &App) -> usize {
        app.schedules.rows.len()
    }

    fn key(&self, app: &mut App, shortcut: Shortcut, _: KeyCode) -> Option<Action> {
        match shortcut {
            Shortcut::Escape | Shortcut::Cancel if app.schedules.log.is_some() => {
                app.schedules.log = None;
                None
            }
            Shortcut::Reload => Some(Action::RefreshSchedules),
            Shortcut::Enter | Shortcut::Menu => {
                let menu = menu(app.schedules.rows.get(app.page_row())?);
                app.open_menu(menu)
            }
            _ => app.page_key(shortcut),
        }
    }

    fn hint(&self, _: &App) -> &'static str {
        text::SCHEDULE_HINT.get()
    }

    fn draw(&self, app: &mut App, frame: &mut Frame<'_>, area: Rect) {
        let details_height = if app.schedules.rows.is_empty() {
            0
        } else if app.schedules.log.is_some() {
            // Leave a few rows of the list above the log.
            area.height.saturating_sub(6).max(8).min(area.height)
        } else {
            area.height.saturating_sub(3).min(8)
        };
        let [list, details] =
            Layout::vertical([Constraint::Min(0), Constraint::Length(details_height)]).areas(area);
        let rows = app.schedules.rows.iter();
        let items = rows
            .map(|row| {
                let (rule, last, next, folder) = values(row);
                ListItem::new(format!(
                    "{} · {} · {rule} · {last} / {next} · {folder}",
                    row.name.lines().next().unwrap_or_default(),
                    status(row),
                ))
            })
            .collect();
        let empty = text::NO_SCHEDULES.get();
        app.draw_page_list(frame, list, text::SCHEDULES, items, empty);

        let Some(row) = app.schedules.rows.get(app.page_row()) else {
            return;
        };
        let log = app.schedules.log.as_ref();
        if let Some((_, log)) = log.filter(|(key, _)| row.key == *key) {
            let mut lines: Vec<_> = log.iter().map(|line| Line::from(line.as_str())).collect();
            if lines.is_empty() {
                lines.push(Line::from(text::NO_SCHEDULE_LOG.get()));
            }
            let paragraph = Paragraph::new(lines)
                .block(app.pane_block(text::SCHEDULE_LOG.get(), true))
                .wrap(Wrap { trim: false });
            let bottom = paragraph
                .line_count(details.width.saturating_sub(2))
                .saturating_sub(usize::from(details.height));
            frame.render_widget(paragraph.scroll((bottom as u16, 0)), details);
            return;
        }
        let (rule, last, next, folder) = values(row);
        let lines = vec![
            Line::from(format!("{} · {}", row.name, status(row))).bold(),
            Line::from(format!("{}  {rule}", text::SCHEDULE_RULE.get())),
            Line::from(format!("{}  {last}", text::SCHEDULE_LAST_RUN.get())),
            Line::from(format!("{}  {next}", text::SCHEDULE_NEXT_RUN.get())),
            Line::from(format!("{}  {folder}", text::SCHEDULE_FOLDER.get())),
        ];
        frame.render_widget(
            Paragraph::new(lines)
                .block(app.pane_block(text::SCHEDULE_DETAILS.get(), true))
                .wrap(Wrap { trim: true }),
            details,
        );
    }
}

fn menu(row: &Schedule) -> Menu {
    let change = |change| {
        let key = row.key.clone();
        move |_: &mut App| Some(Action::ChangeSchedule(key, change))
    };
    let (timed, logged) = (row.key.clone(), row.key.clone());
    let rule = row.rule.clone().unwrap_or_default();
    let time = Menu::new(text::SCHEDULE_TIME)
        .note(text::SCHEDULE_TIME_NOTE)
        .input(rule.clone(), move |_, time| {
            (time != rule).then_some(Action::SetScheduleTime(timed, time))
        });
    let menu = Menu::new(text::SCHEDULE_ACTIONS).about(&row.name);
    let menu = match row.enabled {
        Some(true) => menu.option(text::SCHEDULE_PAUSE.get(), change(ScheduleChange::Toggle)),
        Some(false) => menu.option(text::SCHEDULE_ENABLE.get(), change(ScheduleChange::Toggle)),
        None => menu.skip(),
    };
    menu.option(text::SCHEDULE_RUN.get(), change(ScheduleChange::Run))
        .option(text::SCHEDULE_TIME.get().trim(), |app| app.open_menu(time))
        .option(text::SCHEDULE_VIEW_LOG.get(), |_| {
            Some(Action::ScheduleLog(logged))
        })
}

fn status(row: &Schedule) -> String {
    let status = match row.enabled {
        _ if row.running => text::SCHEDULE_RUNNING,
        Some(true) => text::SCHEDULE_ENABLED,
        Some(false) => text::SCHEDULE_PAUSED,
        None => text::SCHEDULE_UNKNOWN,
    }
    .get();
    match row.last_succeeded {
        Some(true) => format!("{status} ✓"),
        Some(false) => format!("{status} ✗ {}", text::SCHEDULE_FAILED.get()),
        None => status.into(),
    }
}

/// The rule, the last and the next run, and the folder.
fn values(row: &Schedule) -> (String, String, String, String) {
    let unknown = || "—".to_owned();
    let date = |at: Option<i64>| {
        at.and_then(|at| screen::local_date(at, "%Y-%m-%d %H:%M"))
            .unwrap_or_else(unknown)
    };
    let rule = row.rule.as_ref();
    (
        rule.map_or_else(unknown, |rule| rule.lines().collect::<Vec<_>>().join(" ")),
        date(row.last_run_ms),
        date(row.next_run_ms),
        row.folder.clone().unwrap_or_else(unknown),
    )
}
