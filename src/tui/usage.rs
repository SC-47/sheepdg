//! The page with each agent's subscription limits.

use std::sync::mpsc::{Receiver, TryRecvError};

use ratatui::{
    layout::{Position, Rect},
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::{Paragraph, Wrap},
    Frame,
};

use super::{agent_name, launch, screen, Action, App, LaunchTarget, Menu, Program, View};
use crate::{
    i18n::text,
    usage::{self, Limit, Reset, ResetCredits, ResetOutcome, Usage, Window},
    Agent, Paths,
};

const BAR: usize = 20;

#[derive(Default)]
pub(super) struct UsagePage {
    rows: Vec<Usage>,
    loading: Option<Receiver<Usage>>,
    resetting: Option<(Receiver<ResetOutcome>, Paths)>,
    /// The key of a reset without a definite result, and how many were left.
    reset_key: Option<(String, u64)>,
    reset_status: Option<ResetOutcome>,
    reset_lines: Vec<(Agent, Rect)>,
}

impl App {
    pub fn start_usage(&mut self, paths: &Paths) {
        if !self.usage_working() {
            self.usage.reset_status = None;
            self.usage.loading = Some(usage::start(paths));
        }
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

    pub fn show_usage(&mut self, row: Usage) {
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

    fn usage_row(&self, agent: Agent) -> Option<&Usage> {
        self.usage.rows.iter().find(|row| row.agent == agent)
    }

    fn can_reset_usage(&self, agent: Agent) -> bool {
        self.usage.resetting.is_none()
            && self.usage_row(agent).is_some_and(|row| match agent {
                Agent::Codex => row.reset_credits.is_some_and(|credits| credits.count > 0),
                Agent::Claude => matches!(row.limits, Ok(Some(_))),
            })
    }

    pub(super) fn usage_reset_menu(&mut self, agent: Agent) {
        if self.can_reset_usage(agent)
            && self
                .usage
                .reset_lines
                .iter()
                .any(|(shown, _)| *shown == agent)
        {
            self.menu = Some(Menu::ConfirmUsageReset(agent));
        }
    }

    pub(super) fn usage_reset_click(&mut self, point: Position) {
        if let Some((agent, _)) = self
            .usage
            .reset_lines
            .iter()
            .find(|(_, area)| area.contains(point))
        {
            self.usage_reset_menu(*agent);
        }
    }

    pub(super) fn confirm_usage_reset(&mut self, agent: Agent) -> Option<Action> {
        if !self.can_reset_usage(agent) {
            return None;
        }
        match agent {
            Agent::Codex => Some(Action::ResetUsage),
            Agent::Claude => {
                let folder = self
                    .new_folder()
                    .filter(|folder| folder.is_dir())
                    .unwrap_or_else(|| self.home.clone());
                self.open_view(View::Conversations);
                self.request_launch(LaunchTarget::New(folder, Program::ClaudeReset))
            }
        }
    }

    pub(super) fn usage_reset_confirmation(
        &self,
        agent: Agent,
    ) -> (&'static str, Vec<Line<'static>>) {
        let language = self.language;
        if agent == Agent::Claude {
            return (
                text::CLAUDE_RESET_TITLE.get(language),
                vec![
                    Line::from(text::CLAUDE_RESET_WARNING.get(language)),
                    Line::from(text::CLAUDE_RESET_CONFIRM.get(language)),
                ],
            );
        }
        let mut lines = Vec::new();
        if let Some(row) = self.usage_row(agent) {
            if let Some(credits) = row.reset_credits {
                lines.push(Line::from(text::resets_left(credits.count).get(language)));
            }
            lines.push(Line::from(text::CODEX_RESET_WARNING.get(language)));
            if let Ok(Some(limits)) = &row.limits {
                lines.extend(limits.iter().map(|limit| {
                    let window = self.limit_window(limit);
                    let label = match &limit.model {
                        Some(model) => format!("{model} · {window}"),
                        None => window,
                    };
                    let used = text::usage_used(limit.used_percent).get(language);
                    Line::from(format!("{label}  {used}"))
                }));
            }
        }
        lines.push(Line::from(text::CODEX_RESET_CONFIRM.get(language)));
        (text::CODEX_RESET_TITLE.get(language), lines)
    }

    pub(super) fn render_usage(&mut self, frame: &mut Frame<'_>, body: Rect) {
        let language = self.language;
        let mut lines = Vec::new();
        let mut options = Vec::new();
        if self.usage.resetting.is_some() {
            lines.push(Line::from(text::USAGE_RESETTING.get(language)).yellow());
        } else if let Some(outcome) = self.usage.reset_status {
            let status = match outcome {
                ResetOutcome::Reset => text::USAGE_RESET_DONE,
                ResetOutcome::NothingToReset => text::USAGE_RESET_NOT_NEEDED,
                ResetOutcome::NoCredit => text::USAGE_RESET_NONE,
                ResetOutcome::Unconfirmed => text::USAGE_RESET_UNCONFIRMED,
            };
            lines.push(Line::from(status.get(language)).yellow());
        }
        for row in &self.usage.rows {
            if matches!(row.limits, Ok(None)) {
                continue;
            }
            lines.push(Line::from(agent_name(row.agent, language)).bold());
            let limits = match &row.limits {
                Ok(limits) => limits.as_deref().unwrap_or_default(),
                Err(error) => {
                    lines
                        .push(Line::from(format!("  {}", language.error(error.as_ref()))).yellow());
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
                    Span::raw(format!("  {model}")).bold().magenta(),
                    Span::raw(format!("  {}", text::USAGE_SEPARATE.get(language))).dim(),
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
                    Some(Line::from(text::CLAUDE_RESET_OPTION.get(language)))
                }
                Agent::Claude => None,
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
            lines.push(Line::from(text::USAGE_LOADING.get(language)).yellow());
        } else if lines.is_empty() {
            lines.push(Line::from(text::USAGE_NO_AGENTS.get(language)).yellow());
        }
        let title = if self.usage_remaining {
            text::USAGE_LEFT_TITLE
        } else {
            text::USAGE_USED_TITLE
        };
        let block = self.pane_block(title.get(language), true);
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
        let language = self.language;
        if credits.count == 0 {
            return Line::from(text::resets_left(0).get(language)).dim();
        }
        let label = match credits
            .first_expiry
            .map(screen::local_time)
            .filter(|at| !at.is_empty())
        {
            Some(at) => text::use_reset_expiry(credits.count, at),
            None => text::use_reset(credits.count),
        };
        Line::from(label.get(language))
    }

    fn limit_window(&self, limit: &Limit) -> String {
        let language = self.language;
        match limit.window {
            Window::Session => text::USAGE_SESSION.get(language).to_owned(),
            Window::Week => text::USAGE_WEEK.get(language).to_owned(),
            Window::Hours(hours) => text::usage_hours(hours).get(language),
        }
    }

    fn limit_line(&self, limit: &Limit) -> Line<'static> {
        let language = self.language;
        let left = 100 - limit.used_percent;
        let (percent, label) = if self.usage_remaining {
            (left, text::usage_left(format_args!("{left:>3}")))
        } else {
            let used = limit.used_percent;
            (used, text::usage_used(format_args!("{used:>3}")))
        };
        let color = match left {
            0..=10 => Color::Red,
            11..=30 => Color::Yellow,
            _ => Color::Green,
        };
        let filled = (usize::from(percent) * BAR).div_ceil(100);
        let window = self.limit_window(limit);
        let padding = 10_usize.saturating_sub(Line::from(window.as_str()).width());
        let mut spans = vec![
            Span::raw(format!("    {window}{}", " ".repeat(padding))),
            Span::styled("█".repeat(filled), Style::new().fg(color)),
            Span::raw("░".repeat(BAR - filled)).dim(),
            Span::styled(format!("  {}", label.get(language)), Style::new().fg(color)),
        ];
        let resets = limit.resets.as_ref().map(|resets| match resets {
            Reset::Text(at) => at.clone(),
            Reset::At(at) => screen::local_time(*at),
        });
        if let Some(at) = resets {
            spans.push(Span::raw(format!("  {}", text::usage_resets(at).get(language))).dim());
        }
        Line::from(spans)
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
        let codex = |count: Option<u64>| Usage {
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
