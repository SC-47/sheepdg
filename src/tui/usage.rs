//! The page with each agent's subscription limits.

use std::{
    sync::mpsc::{Receiver, TryRecvError},
    time::{Duration, Instant},
};

use crossterm::event::KeyCode;
use ratatui::{
    layout::{Position, Rect},
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::{Paragraph, Wrap},
    Frame,
};

use super::{
    keys::Shortcut, launch, menu::Menu, page::Page, screen, Action, App, LaunchTarget, Program,
};
use crate::{
    i18n::{explain, text},
    usage::{self, Limit, Reset, ResetCredits, ResetOutcome, Usage as AgentUsage, Window},
    Agent, Paths,
};

const BAR: usize = 20;
const REFRESH_INTERVAL: Duration = Duration::from_secs(5 * 60);

#[derive(Default)]
pub(super) struct Limits {
    /// Whether to show what is used instead of what is left.
    show_used: bool,
    rows: Vec<AgentUsage>,
    loading: Option<Receiver<AgentUsage>>,
    last_read: Option<Instant>,
    resetting: Option<(Receiver<ResetOutcome>, Paths)>,
    /// The key of a reset without a definite result, and how many were left.
    reset_key: Option<(String, u64)>,
    reset_status: Option<ResetOutcome>,
    reset_lines: Vec<(Agent, Rect)>,
}

impl Limits {
    pub fn new(show_used: bool) -> Self {
        Self {
            show_used,
            ..Self::default()
        }
    }
}

/// The page itself.
pub(super) struct Usage;

impl Page for Usage {
    fn key(&self, app: &mut App, shortcut: Shortcut, key: KeyCode) -> Option<Action> {
        match (shortcut, key) {
            (Shortcut::Reload, _) => return Some(Action::RefreshUsage),
            (Shortcut::Enter | Shortcut::Menu, _) => {
                return Some(app.toggle_usage_mode());
            }
            (Shortcut::Number, KeyCode::Char('3')) => app.usage_reset_menu(Agent::Codex),
            (Shortcut::Number, KeyCode::Char('2')) => app.usage_reset_menu(Agent::Claude),
            _ => return app.page_key(shortcut),
        }
        None
    }

    fn click(&self, app: &mut App, point: Position) {
        let mut options = app.usage.reset_lines.iter();
        if let Some((agent, _)) = options.find(|(_, area)| area.contains(point)) {
            app.usage_reset_menu(*agent);
        }
    }

    fn hint(&self, _: &App) -> &'static str {
        text::USAGE_HINT.get()
    }

    fn draw(&self, app: &mut App, frame: &mut Frame<'_>, area: Rect) {
        app.draw_usage(frame, area);
    }
}

impl App {
    pub fn start_usage(&mut self, paths: &Paths) {
        if !self.usage_working() {
            self.usage.reset_status = None;
            self.read_usage(paths, Instant::now());
        }
    }

    fn read_usage(&mut self, paths: &Paths, now: Instant) {
        self.usage.loading = Some(usage::start(paths));
        self.usage.last_read = Some(now);
    }

    /// Starts a due refresh and returns the next time the idle UI should wake.
    pub fn refresh_usage_corner(&mut self, paths: &Paths, now: Instant) -> Option<Instant> {
        if !self.usage_corner || self.usage_working() {
            return None;
        }
        let next = self.usage.last_read.map(|at| at + REFRESH_INTERVAL);
        if next.is_some_and(|at| at > now) {
            return next;
        }
        self.read_usage(paths, now);
        None
    }

    pub(super) fn usage_shows_used(&self) -> bool {
        self.usage.show_used
    }

    pub(super) fn toggle_usage_mode(&mut self) -> Action {
        self.usage.show_used = !self.usage.show_used;
        Action::SaveUsageMode(self.usage.show_used)
    }

    pub(super) fn draw_usage_corner(&self, frame: &mut Frame<'_>, area: Rect, hints: [usize; 2]) {
        let mut rows = self.usage.rows.iter().filter_map(|row| match &row.limits {
            Ok(Some(limits)) if !limits.is_empty() => Some((row.agent, limits.as_slice())),
            _ => None,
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
                let first_block = self.usage_block(first.0, first.1, name_width, &label_widths);
                let second_block = self.usage_block(second.0, second.1, name_width, &label_widths);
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
                let block = self.usage_block(first.0, first.1, 0, &[]);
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
        agent: Agent,
        limits: &'a [Limit],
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
            let (percent, warning, accent) = self.usage_display(limit);
            let label_padding = label_width.saturating_sub(label.width());
            spans.extend([Span::raw("  "), label, Span::raw(" ".repeat(label_padding))]);
            let style = match accent {
                Some(color) => Style::new().fg(color).bold(),
                None => Style::default(),
            };
            spans.push(Span::styled(format!("{percent:>4}%"), style));
            // The last marker is not padded, so that the line ends at its text.
            let width = if index + 1 == limits.len() { 0 } else { 3 };
            spans.push(Span::styled(format!("{warning:<width$}"), style));
        }
        Line::from(spans)
    }

    fn usage_label<'a>(&self, limit: &'a Limit) -> Span<'a> {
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

    fn usage_display(&self, limit: &Limit) -> (u8, &'static str, Option<Color>) {
        let used = limit.used_percent.min(100);
        let percent = if self.usage.show_used {
            used
        } else {
            100 - used
        };
        let (warning, accent) =
            usage_warning(used, self.usage_yellow_percent, self.usage_red_percent);
        (percent, warning, accent)
    }

    pub fn usage_working(&self) -> bool {
        self.usage.loading.is_some() || self.usage.resetting.is_some()
    }

    pub fn start_usage_reset(&mut self, paths: &Paths) {
        if !self.can_reset_usage(Agent::Codex) {
            return;
        }
        let left = self.resets_left().unwrap_or_default();
        let (key, _) = self
            .usage
            .reset_key
            .get_or_insert_with(|| (launch::new_session_id(), left));
        self.usage.resetting = Some((usage::start_reset(paths, key.clone()), paths.clone()));
        self.usage.loading = None;
        self.usage.reset_status = None;
    }

    /// Returns whether the page changed.
    pub fn poll_usage(&mut self) -> bool {
        if let Some((resetting, paths)) = &self.usage.resetting {
            let outcome = match resetting.try_recv() {
                Ok(outcome) => outcome,
                Err(TryRecvError::Empty) => return false,
                Err(TryRecvError::Disconnected) => ResetOutcome::Unconfirmed,
            };
            if outcome != ResetOutcome::Unconfirmed {
                self.usage.reset_key = None;
                if let Some(row) = self
                    .usage
                    .rows
                    .iter_mut()
                    .find(|row| row.agent == Agent::Codex)
                {
                    row.reset_credits = None;
                }
            }
            self.usage.reset_status = Some(outcome);
            self.usage.loading = Some(usage::start(paths));
            self.usage.last_read = Some(Instant::now());
            self.usage.resetting = None;
            return true;
        }
        let Some(loading) = &self.usage.loading else {
            return false;
        };
        match loading.try_recv() {
            Ok(row) => self.show_usage(row),
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => self.usage.loading = None,
        }
        true
    }

    pub fn show_usage(&mut self, row: AgentUsage) {
        self.usage.rows.retain(|old| old.agent != row.agent);
        self.usage.rows.push(row);
        self.usage.rows.sort_by_key(|row| row.agent);
        // The unconfirmed reset went through after all: the next needs its own key.
        if let (Some((_, before)), Some(left)) = (&self.usage.reset_key, self.resets_left()) {
            if left < *before {
                self.usage.reset_key = None;
                self.usage.reset_status = Some(ResetOutcome::Reset);
            }
        }
    }

    fn resets_left(&self) -> Option<u64> {
        let credits = self.usage_row(Agent::Codex)?.reset_credits?;
        Some(credits.count)
    }

    fn usage_row(&self, agent: Agent) -> Option<&AgentUsage> {
        self.usage.rows.iter().find(|row| row.agent == agent)
    }

    fn can_reset_usage(&self, agent: Agent) -> bool {
        self.usage.resetting.is_none()
            && self.usage_row(agent).is_some_and(|row| match agent {
                Agent::Codex => row.reset_credits.is_some_and(|credits| credits.count > 0),
                Agent::Claude => matches!(row.limits, Ok(Some(_))),
                _ => false,
            })
    }

    fn usage_reset_menu(&mut self, agent: Agent) {
        let shown = self.usage.reset_lines.iter().any(|(row, _)| *row == agent);
        if !shown || !self.can_reset_usage(agent) {
            return;
        }
        self.menu = Some(if agent == Agent::Claude {
            Menu::new(text::CLAUDE_RESET_TITLE)
                .wrapped()
                .note(text::CLAUDE_RESET_WARNING)
                .option(text::CLAUDE_RESET_CONFIRM.get(), Self::open_limit_reset)
        } else {
            self.codex_reset_menu()
        });
    }

    /// Lets Claude Code itself ask and reset, in the selected folder.
    fn open_limit_reset(&mut self) -> Option<Action> {
        let folder = self
            .new_folder()
            .filter(|folder| folder.is_dir())
            .unwrap_or_else(|| self.home.clone());
        self.page = None;
        let target = LaunchTarget::New(folder, Program::LimitReset);
        Some(Action::Launch(target))
    }

    fn codex_reset_menu(&self) -> Menu {
        let mut menu = Menu::new(text::CODEX_RESET_TITLE).wrapped();
        if let Some(left) = self.resets_left() {
            menu = menu.line(text::resets_left(left).get());
        }
        menu = menu.note(text::CODEX_RESET_WARNING);
        if let Some(Ok(Some(limits))) = self.usage_row(Agent::Codex).map(|row| &row.limits) {
            for limit in limits {
                let window = limit_window(limit);
                let label = match &limit.model {
                    Some(model) => format!("{model} · {window}"),
                    None => window,
                };
                let used = text::usage_used(limit.used_percent).get();
                menu = menu.line(format!("{label}  {used}"));
            }
        }
        menu.option(text::CODEX_RESET_CONFIRM.get(), |app| {
            app.can_reset_usage(Agent::Codex)
                .then_some(Action::ResetUsage)
        })
    }

    fn draw_usage(&mut self, frame: &mut Frame<'_>, body: Rect) {
        let mut lines = Vec::new();
        let mut options = Vec::new();
        if self.usage.resetting.is_some() {
            lines.push(Line::from(text::USAGE_RESETTING.get()).yellow());
        } else if let Some(outcome) = self.usage.reset_status {
            let status = match outcome {
                ResetOutcome::Reset => text::USAGE_RESET_DONE,
                ResetOutcome::NothingToReset => text::USAGE_RESET_NOT_NEEDED,
                ResetOutcome::NoCredit => text::USAGE_RESET_NONE,
                ResetOutcome::Unconfirmed => text::USAGE_RESET_UNCONFIRMED,
            };
            lines.push(Line::from(status.get()).yellow());
        }
        for row in &self.usage.rows {
            if matches!(row.limits, Ok(None)) {
                continue;
            }
            lines.push(Line::from(Span::styled(
                row.agent.name(),
                Style::new().bold(),
            )));
            let limits = match &row.limits {
                Ok(limits) => limits.as_deref().unwrap_or_default(),
                Err(error) => {
                    lines.push(Line::from(format!("  {}", explain(error))).yellow());
                    &[]
                }
            };
            lines.extend(
                limits
                    .iter()
                    .filter(|limit| limit.model.is_none())
                    .map(|limit| self.limit_line(limit)),
            );
            let mut models: Vec<_> = limits.iter().filter_map(|row| row.model.as_ref()).collect();
            models.dedup();
            for model in models {
                lines.push(Line::from(vec![
                    Span::styled(format!("  {model}"), Style::default()),
                    Span::raw(format!("  {}", text::USAGE_SEPARATE.get())).dim(),
                ]));
                lines.extend(
                    limits
                        .iter()
                        .filter(|limit| limit.model.as_ref() == Some(model))
                        .map(|limit| self.limit_line(limit)),
                );
            }
            let option = match row.agent {
                Agent::Codex => row
                    .reset_credits
                    .map(|credits| self.codex_reset_line(credits)),
                Agent::Claude if matches!(row.limits, Ok(Some(_))) => {
                    Some(Line::from(text::CLAUDE_RESET_OPTION.get()))
                }
                _ => None,
            };
            if let Some(option) = option {
                if self.can_reset_usage(row.agent) {
                    options.push((row.agent, lines.len()));
                }
                lines.push(if self.usage.resetting.is_some() {
                    option.dim()
                } else {
                    option
                });
            }
            lines.push(Line::default());
        }
        if self.usage.loading.is_some() {
            lines.push(Line::from(text::USAGE_LOADING.get()).yellow());
        } else if lines.is_empty() {
            lines.push(Line::from(text::USAGE_NO_AGENTS.get()).yellow());
        }
        let title = if self.usage.show_used {
            text::USAGE_USED_TITLE
        } else {
            text::USAGE_LEFT_TITLE
        };
        let block = self.pane_block(title.get(), true);
        let inner = block.inner(body);
        let wrap = Wrap { trim: false };
        self.usage.reset_lines.clear();
        let mut previous = 0;
        let mut y = inner.y;
        for (agent, index) in options {
            let height = Paragraph::new(lines[previous..index].to_vec())
                .wrap(wrap)
                .line_count(inner.width);
            y = y.saturating_add(height.min(usize::from(inner.height)) as u16);
            if y >= inner.bottom() || inner.width < 4 {
                break;
            }
            let height = Paragraph::new(lines[index].clone())
                .wrap(wrap)
                .line_count(inner.width);
            self.usage.reset_lines.push((
                agent,
                Rect::new(
                    inner.x,
                    y,
                    inner.width,
                    height.min(usize::from(inner.bottom() - y)) as u16,
                ),
            ));
            previous = index;
        }
        frame.render_widget(Paragraph::new(lines).block(block).wrap(wrap), body);
    }

    fn codex_reset_line(&self, credits: ResetCredits) -> Line<'static> {
        if credits.count == 0 {
            return Line::from(text::resets_left(0).get()).dim();
        }
        let label = match credits.first_expiry.and_then(reset_time) {
            Some(at) => text::use_reset_expiry(credits.count, at),
            None => text::use_reset(credits.count),
        };
        Line::from(label.get())
    }

    fn limit_line(&self, limit: &Limit) -> Line<'static> {
        let (percent, warning, accent) = self.usage_display(limit);
        let padded = format_args!("{percent:>3}");
        let label = if self.usage.show_used {
            text::usage_used(padded)
        } else {
            text::usage_left(padded)
        };
        let window = limit_window(limit);
        let padding = 10_usize.saturating_sub(Line::from(window.as_str()).width());
        let low = accent.is_some();
        let mut spans = vec![
            Span::styled(
                format!("    {window}{}", " ".repeat(padding)),
                if low {
                    Style::new().bold()
                } else {
                    Style::default()
                },
            ),
            usage_bar(BAR, percent, accent),
            Span::styled(
                format!("  {}{warning}", label.get()),
                match accent {
                    Some(color) => Style::new().fg(color).bold(),
                    None => Style::default(),
                },
            ),
        ];
        let resets = limit.resets.as_ref().map(|resets| match resets {
            Reset::Text(at) => at.clone(),
            Reset::At(at) => reset_time(*at).unwrap_or_default(),
        });
        if let Some(at) = resets {
            spans.push(Span::raw(format!("  {}", text::usage_resets(at).get())).dim());
        }
        Line::from(spans)
    }
}

fn usage_bar(cells: usize, percent: u8, accent: Option<Color>) -> Span<'static> {
    const PARTIAL: [char; 8] = ['░', '▏', '▎', '▍', '▌', '▋', '▊', '▉'];
    let eighths = (usize::from(percent) * cells * 8 + 50) / 100;
    let bar: String = (0..cells)
        .map(|cell| match eighths.saturating_sub(cell * 8) {
            8.. => '█',
            partial => PARTIAL[partial],
        })
        .collect();
    match accent {
        Some(color) => Span::raw(bar).fg(color).bold(),
        None => Span::raw(bar),
    }
}

fn usage_warning(used: u8, yellow: u8, red: u8) -> (&'static str, Option<Color>) {
    if used >= red {
        (" !!", Some(Color::Red))
    } else if used >= yellow {
        (" !", Some(Color::Yellow))
    } else {
        ("", None)
    }
}

fn reset_time(secs: i64) -> Option<String> {
    screen::local_date(secs.checked_mul(1000)?, "%b %-d, %H:%M")
}

fn limit_window(limit: &Limit) -> String {
    match limit.window {
        Window::Session => text::USAGE_SESSION.get().to_owned(),
        Window::Week => text::USAGE_WEEK.get().to_owned(),
        Window::Hours(hours) => text::usage_hours(hours).get(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Catalog, State};

    #[test]
    fn an_unconfirmed_reset_keeps_its_key_until_the_count_drops() {
        let home = std::path::PathBuf::from("/fixture");
        let paths = Paths::new(home.clone(), &home, &home);
        let mut app = App::new(Catalog::new(&paths, State::default(), vec![], vec![]), home);
        let codex = |count: Option<u64>| AgentUsage {
            agent: Agent::Codex,
            limits: Ok(Some(Vec::new())),
            reset_credits: count.map(|count| ResetCredits {
                count,
                first_expiry: None,
            }),
        };
        app.usage.reset_key = Some(("key".into(), 2));
        for unchanged in [Some(2), None, Some(3)] {
            app.show_usage(codex(unchanged));
            assert!(app.usage.reset_key.is_some(), "{unchanged:?}");
        }
        app.show_usage(codex(Some(1)));
        assert!(app.usage.reset_key.is_none());
        assert_eq!(app.usage.reset_status, Some(ResetOutcome::Reset));
    }
}

#[cfg(test)]
mod warning_tests {
    use super::*;

    #[test]
    fn default_warning_thresholds_are_inclusive() {
        let config = crate::Config::default();
        let warning =
            |used| usage_warning(used, config.usage_yellow_percent, config.usage_red_percent);
        assert_eq!(warning(74), ("", None));
        assert_eq!(warning(75), (" !", Some(Color::Yellow)));
        assert_eq!(warning(89), (" !", Some(Color::Yellow)));
        assert_eq!(warning(90), (" !!", Some(Color::Red)));
        assert_eq!(warning(100), (" !!", Some(Color::Red)));
    }

    #[test]
    fn custom_thresholds_apply_with_red_taking_precedence() {
        assert_eq!(usage_warning(39, 40, 60), ("", None));
        assert_eq!(usage_warning(40, 40, 60), (" !", Some(Color::Yellow)));
        assert_eq!(usage_warning(60, 40, 60), (" !!", Some(Color::Red)));
        assert_eq!(usage_warning(59, 80, 60), ("", None));
        assert_eq!(usage_warning(60, 80, 60), (" !!", Some(Color::Red)));
    }
}
