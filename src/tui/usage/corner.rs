//! The footer keeps successful limits independently of the details page.

use std::{
    collections::BTreeMap,
    env,
    ffi::OsStr,
    fs::{self, File, Permissions},
    io::{Read, Write},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

use chrono::{DateTime, Datelike, NaiveDateTime};
use ratatui::{
    layout::Rect,
    style::{Style, Stylize},
    text::{Line, Span},
    Frame,
};
use serde::{Deserialize, Serialize};

use super::{
    screen, text, usage, Agent, AgentUsage, App, Limits, Paths, Reset, UsageCornerAgent, Window,
};
use crate::store::replace_file_with_permissions;

const MAX_CACHE_BYTES: u64 = 64 * 1024;
/// Claude's model limit that appears only after a live read. Its column is kept
/// from the start so the footer does not shift when it first shows up.
const RESERVED_MODEL: &str = "Fable";
static PLACEHOLDERS: [CornerLimit; 2] = [placeholder(Window::Session), placeholder(Window::Week)];

const fn placeholder(window: Window) -> CornerLimit {
    CornerLimit {
        window,
        model: None,
        used: 0,
        reset_at: None,
        unavailable: false,
    }
}

/// Adds the reserved model column to Claude when it is missing. Until any
/// successful read is known, it shows `--%`. Once one is known (saved or live),
/// a missing Fable limit means this account has no access to it, so the
/// column says so. Only successful reads are saved, so this holds after a restart.
fn reserve_model(agent: Agent, mut limits: Vec<CornerLimit>, known: bool) -> Vec<CornerLimit> {
    let reserved = limits
        .iter()
        .any(|limit| limit.model.as_deref() == Some(RESERVED_MODEL));
    if agent == Agent::Claude && !reserved {
        limits.push(CornerLimit {
            window: Window::Week,
            model: Some(RESERVED_MODEL.to_owned()),
            used: 0,
            reset_at: Some(0),
            unavailable: known,
        });
    }
    limits
}

#[derive(Default)]
pub(super) struct Corner {
    file: Option<PathBuf>,
    installed: Vec<Agent>,
    rows: BTreeMap<Agent, CornerRow>,
}

#[derive(Deserialize, Serialize)]
struct CornerRow {
    limits: Vec<CornerLimit>,
    #[serde(skip)]
    live: bool,
}

#[derive(Clone, Deserialize, Eq, PartialEq, Serialize)]
struct CornerLimit {
    window: Window,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<String>,
    used: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    reset_at: Option<i64>,
    /// Set for a limit this account cannot use, shown in place of a value.
    #[serde(skip)]
    unavailable: bool,
}

impl CornerLimit {
    fn current(&self, now: i64, live: bool) -> bool {
        // A window without a usable reset can only be shown after a live read.
        self.reset_at.map_or(live, |at| at > now)
    }
}

impl Corner {
    pub(super) fn new(paths: &Paths, path: &OsStr, load_saved: bool) -> Self {
        let file = paths.data_dir.join("usage-corner.json");
        let installed = usage::agents()
            .filter(|agent| {
                env::split_paths(path).any(|dir| dir.join(agent.spec().start[0]).is_file())
            })
            .collect();
        Self {
            rows: if load_saved {
                Self::load(&file)
            } else {
                BTreeMap::new()
            },
            file: Some(file),
            installed,
        }
    }

    pub(super) fn is_initialized(&self) -> bool {
        self.file.is_some()
    }

    fn load(path: &Path) -> BTreeMap<Agent, CornerRow> {
        let mut bytes = Vec::new();
        let Ok(file) = File::open(path) else {
            return BTreeMap::new();
        };
        if file
            .take(MAX_CACHE_BYTES + 1)
            .read_to_end(&mut bytes)
            .is_err()
            || bytes.len() as u64 > MAX_CACHE_BYTES
        {
            return BTreeMap::new();
        }
        let mut rows: BTreeMap<Agent, CornerRow> =
            serde_json::from_slice(&bytes).unwrap_or_default();
        rows.retain(|agent, row| agent.spec().usage.is_some() && !row.limits.is_empty());
        rows
    }

    pub(super) fn record(&mut self, row: &AgentUsage, now: i64) -> bool {
        let Ok(Some(limits)) = &row.limits else {
            return false;
        };
        if limits.is_empty() || row.agent.spec().usage.is_none() {
            return false;
        }
        let limits: Vec<_> = limits
            .iter()
            .map(|limit| CornerLimit {
                window: limit.window.clone(),
                model: limit.model.clone(),
                used: limit.used_percent,
                reset_at: match &limit.resets {
                    Some(Reset::At(at)) => Some(*at),
                    Some(Reset::Text(at)) => local_reset(at, now),
                    None => None,
                },
                unavailable: false,
            })
            .collect();
        if let Some(old) = self.rows.get_mut(&row.agent) {
            if limits == old.limits {
                old.live = true;
                return false;
            }
        }
        self.rows
            .insert(row.agent, CornerRow { limits, live: true });
        true
    }

    pub(super) fn save(&self) -> crate::error::Result<()> {
        let Some(path) = &self.file else {
            return Ok(());
        };
        let bytes = serde_json::to_vec(&self.rows)?;
        if bytes.len() as u64 > MAX_CACHE_BYTES {
            return Ok(());
        }
        fs::create_dir_all(path.parent().expect("the cache includes a folder"))?;
        replace_file_with_permissions(path, Some(Permissions::from_mode(0o600)), |file| {
            Ok(file.write_all(&bytes)?)
        })
    }
}

/// Claude gives a local date, with a year only when the reset falls in
/// another year. Without one, use the closest occurrence to the read, so a
/// reset just past does not become a reset next year.
fn local_reset(label: &str, now: i64) -> Option<i64> {
    let (date, time) = label.split_once(',')?;
    let (stated, time) = match time.split_once(',') {
        Some((year, time)) => (Some(year.trim().parse::<i32>().ok()?), time),
        None => (None, time),
    };
    let time = time.trim();
    let (clock, meridiem) = time.split_at_checked(time.len().checked_sub(2)?)?;
    let clock = clock.trim_end();
    let minutes = if clock.contains(':') { "" } else { ":00" };
    let year = DateTime::from_timestamp(now, 0)?
        .with_timezone(&screen::local_offset(now))
        .year();
    let years = match stated {
        Some(year) => vec![year],
        None => vec![year - 1, year, year + 1],
    };
    years
        .into_iter()
        .filter_map(|year| {
            NaiveDateTime::parse_from_str(
                &format!("{year} {date}, {clock}{minutes}{meridiem}"),
                "%Y %b %d, %I:%M%p",
            )
            .ok()
        })
        .min_by_key(|date| date.and_utc().timestamp().abs_diff(now))
        .and_then(|date| {
            let local = date.and_utc().timestamp();
            // Try the offsets on both sides of a possible DST change, choosing
            // the earlier instant if the local time occurs twice.
            [local - 86_400, local + 86_400]
                .into_iter()
                .map(screen::local_offset)
                .filter_map(|offset| date.and_local_timezone(offset).single())
                .filter(|at| screen::local_offset(at.timestamp()) == *at.offset())
                .map(|at| at.timestamp())
                .min()
        })
}

impl Limits {
    pub(in crate::tui) fn usage_corner_choices(&self) -> [Option<Agent>; 2] {
        let mut defaults = usage::agents().filter(|agent| {
            self.corner.rows.contains_key(agent) || self.corner.installed.contains(agent)
        });
        self.corner_choices.map(|choice| {
            let default = defaults.next();
            match choice {
                Some(UsageCornerAgent::Agent(agent)) => Some(agent),
                Some(UsageCornerAgent::None) => None,
                None => default,
            }
        })
    }

    pub(super) fn corner_agents(&self) -> [Option<Agent>; 2] {
        let [first, second] = self.usage_corner_choices();
        [first, second.filter(|second| Some(*second) != first)]
    }
}

impl App {
    pub(in crate::tui) fn draw_usage_corner(
        &self,
        frame: &mut Frame<'_>,
        area: Rect,
        hints: [usize; 2],
    ) {
        let now = crate::now_ms() / 1000;
        let rows = self.usage.corner_agents().map(|agent| {
            agent.map(|agent| {
                let (limits, live) = match self.usage.corner.rows.get(&agent) {
                    Some(row) => (row.limits.clone(), row.live),
                    None => (PLACEHOLDERS.to_vec(), false),
                };
                let known = self.usage.corner.rows.contains_key(&agent);
                (agent, reserve_model(agent, limits, known), live)
            })
        });
        let mode = if self.usage.show_used {
            text::USAGE_MODE_USED
        } else {
            text::USAGE_MODE_REMAINING
        };
        let mode = Line::from(vec![Span::raw(mode.get()).dim(), Span::raw("  ")]);
        let rooms = hints.map(|hint| usize::from(area.width).saturating_sub(hint + 2));
        let mode_width = mode.width();
        let name_width = rows
            .iter()
            .flatten()
            .map(|(agent, _, _)| Span::raw(agent.name()).width())
            .max()
            .unwrap_or(0);
        let count = rows
            .iter()
            .flatten()
            .map(|(_, limits, _)| limits.len())
            .max()
            .unwrap_or(0);
        let label_widths = (0..count)
            .map(|index| {
                rows.iter()
                    .flatten()
                    .filter_map(|(_, limits, _)| limits.get(index))
                    .map(|limit| self.usage_label(limit).width())
                    .max()
                    .unwrap_or(0)
            })
            .collect::<Vec<_>>();
        let [first, second] = [0, 1].map(|index| {
            rows[index].as_ref().map(|(agent, limits, live)| {
                let row = (*agent, limits.as_slice(), *live);
                self.usage_block(row, now, name_width, &label_widths)
            })
        });
        let first = first.filter(|block| block.width() <= rooms[0].saturating_sub(mode_width));
        let second_room = if first.is_some() {
            rooms[1]
        } else {
            rooms[1].saturating_sub(mode_width)
        };
        let second = second.filter(|block| block.width() <= second_room);
        let blocks = [first, second];
        let Some(width) = blocks.iter().flatten().map(Line::width).max() else {
            return;
        };
        let x = area.right() - width as u16;
        let y = area.bottom() - 2;
        let mode_y = y + u16::from(blocks[0].is_none());
        let mode_width = mode_width as u16;
        frame.render_widget(mode, Rect::new(x - mode_width, mode_y, mode_width, 1));
        for (offset, block) in blocks.into_iter().enumerate() {
            if let Some(block) = block {
                frame.render_widget(block, Rect::new(x, y + offset as u16, width as u16, 1));
            }
        }
    }

    fn usage_block<'a>(
        &self,
        (agent, limits, live): (Agent, &'a [CornerLimit], bool),
        now: i64,
        name_width: usize,
        label_widths: &[usize],
    ) -> Line<'a> {
        let mut spans = Vec::with_capacity(1 + limits.len() * 4);
        spans.push(Span::styled(agent.name(), Style::new().bold()));
        spans.push(Span::raw(" ".repeat(
            name_width.saturating_sub(Span::raw(agent.name()).width()),
        )));
        for (index, limit) in limits.iter().enumerate() {
            let label = self.usage_label(limit);
            let label_width = label_widths
                .get(index)
                .copied()
                .unwrap_or_else(|| label.width());
            let label_padding = label_width.saturating_sub(label.width());
            spans.extend([Span::raw("  "), label, Span::raw(" ".repeat(label_padding))]);
            if limit.current(now, live) {
                let (percent, warning, accent) = self.usage_display(limit.used);
                let style = match accent {
                    Some(color) => Style::new().fg(color).bold(),
                    None => Style::default(),
                };
                spans.push(Span::styled(format!("{percent:>4}%"), style));
                // Reserve the marker columns even at the right edge.
                spans.push(Span::styled(format!("{warning:<3}"), style));
            } else if limit.unavailable {
                // Fill the same eight columns as a value, so the footer keeps its width.
                let text = text::USAGE_LOCKED.get();
                let padding = 8usize.saturating_sub(Span::raw(text).width());
                spans.push(Span::raw(format!("{}{text}", " ".repeat(padding))).dim());
            } else {
                spans.push(Span::raw("  --%").dim());
                spans.push(Span::raw("   "));
            }
        }
        Line::from(spans)
    }

    fn usage_label<'a>(&self, limit: &'a CornerLimit) -> Span<'a> {
        if let Some(model) = &limit.model {
            Span::raw(model.as_str())
        } else {
            Span::raw(match limit.window {
                Window::Session => text::USAGE_SHORT_SESSION.get().into(),
                Window::Week => text::USAGE_SHORT_WEEK.get().into(),
                Window::Hours(hours) => text::usage_short_hours(hours).get(),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_reset_dates_use_the_nearest_year_and_allow_whole_hours() {
        let now = DateTime::parse_from_rfc3339("2026-12-31T12:00:00Z")
            .unwrap()
            .timestamp();
        let next = local_reset("Jan 2, 4:40am", now).unwrap();
        let past = local_reset("Dec 30, 9pm", now).unwrap();
        assert!(past < now && now < next);
        assert_eq!(
            screen::local_date(next * 1000, "%Y-%m-%d %H:%M").as_deref(),
            Some("2027-01-02 04:40")
        );
        assert_eq!(
            screen::local_date(past * 1000, "%Y-%m-%d %H:%M").as_deref(),
            Some("2026-12-30 21:00")
        );
        let stated = local_reset("Jan 2, 2027, 9pm", now).unwrap();
        assert_eq!(
            screen::local_date(stated * 1000, "%Y-%m-%d %H:%M").as_deref(),
            Some("2027-01-02 21:00")
        );
        assert_eq!(local_reset("next week", now), None);
    }
}
