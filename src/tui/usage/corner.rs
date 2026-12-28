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

use super::{screen, text, Agent, AgentUsage, App, Paths, Reset, Window};
use crate::store::replace_file_with_permissions;

const MAX_CACHE_BYTES: u64 = 64 * 1024;
static PLACEHOLDERS: [CornerLimit; 2] = [placeholder(Window::Session), placeholder(Window::Week)];

const fn placeholder(window: Window) -> CornerLimit {
    CornerLimit {
        window,
        model: None,
        used: 0,
        reset_at: None,
    }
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

#[derive(Deserialize, Eq, PartialEq, Serialize)]
struct CornerLimit {
    window: Window,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<String>,
    used: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    reset_at: Option<i64>,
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
        let installed = Agent::ALL
            .iter()
            .copied()
            .filter(|agent| {
                let spec = agent.spec();
                spec.usage.is_some()
                    && env::split_paths(path).any(|dir| dir.join(spec.start[0]).is_file())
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

/// Claude gives a local date without a year. Use the closest occurrence to the
/// read, so a reset just past does not become a reset next year.
fn local_reset(label: &str, now: i64) -> Option<i64> {
    let (date, time) = label.split_once(',')?;
    let time = time.trim();
    let (clock, meridiem) = time.split_at_checked(time.len().checked_sub(2)?)?;
    let clock = clock.trim_end();
    let minutes = if clock.contains(':') { "" } else { ":00" };
    let year = DateTime::from_timestamp(now, 0)?
        .with_timezone(&screen::local_offset(now))
        .year();
    [year - 1, year, year + 1]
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

impl App {
    pub(in crate::tui) fn draw_usage_corner(
        &self,
        frame: &mut Frame<'_>,
        area: Rect,
        hints: [usize; 2],
    ) {
        let now = crate::now_ms() / 1000;
        let corner = &self.usage.corner;
        let mut rows = Agent::ALL.iter().filter_map(|&agent| {
            if let Some(row) = corner.rows.get(&agent) {
                Some((agent, row.limits.as_slice(), row.live))
            } else if corner.installed.contains(&agent) {
                Some((agent, PLACEHOLDERS.as_slice(), false))
            } else {
                None
            }
        });
        let Some(first) = rows.next() else {
            return;
        };
        let second = rows.next();
        let mode = if self.usage.show_used {
            text::USAGE_MODE_USED
        } else {
            text::USAGE_MODE_REMAINING
        };
        let mode = Line::from(vec![Span::raw(mode.get()).dim(), Span::raw("  ")]);
        let rooms = hints.map(|hint| usize::from(area.width).saturating_sub(hint + 2));
        let mode_width = mode.width();
        let first_room = rooms[0].saturating_sub(mode_width);
        let blocks = match second {
            Some(second) => {
                let name_width = Span::raw(first.0.name())
                    .width()
                    .max(Span::raw(second.0.name()).width());
                let label_widths = (0..first.1.len().max(second.1.len()))
                    .map(|index| {
                        [first.1.get(index), second.1.get(index)]
                            .into_iter()
                            .flatten()
                            .map(|limit| self.usage_label(limit).width())
                            .max()
                            .unwrap_or(0)
                    })
                    .collect::<Vec<_>>();
                let first_block = self.usage_block(first, now, name_width, &label_widths);
                let second_block = self.usage_block(second, now, name_width, &label_widths);
                if first_block.width() <= first_room && second_block.width() <= rooms[1] {
                    [Some(first_block), Some(second_block)]
                } else if first_block.width() <= first_room {
                    [Some(first_block), None]
                } else if second_block.width() <= rooms[1].saturating_sub(mode_width) {
                    [None, Some(second_block)]
                } else {
                    [None, None]
                }
            }
            None => {
                let block = self.usage_block(first, now, 0, &[]);
                [((block.width() <= first_room).then_some(block)), None]
            }
        };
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
        assert_eq!(local_reset("next week", now), None);
    }
}
