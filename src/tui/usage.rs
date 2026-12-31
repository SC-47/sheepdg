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
    Agent, Paths, UsageCornerAgent,
};

mod corner;

const BAR: usize = 20;
const REFRESH_INTERVAL: Duration = Duration::from_secs(5 * 60);

#[derive(Default)]
pub(super) struct Limits {
    /// Whether to show what is used instead of what is left.
    show_used: bool,
    rows: Vec<AgentUsage>,
    loading: Option<Loading>,
    corner: corner::Corner,
    pub(super) corner_choices: [Option<UsageCornerAgent>; 2],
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

struct Loading {
    receiver: Receiver<AgentUsage>,
    received: Vec<Agent>,
    corner_only: bool,
    pending_details: Option<Paths>,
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
    /// Set up the footer before the first frame, after applying settings.
    pub fn initialize_usage_corner(&mut self, paths: &Paths, path: &std::ffi::OsStr) {
        self.usage.corner = corner::Corner::new(paths, path, self.usage_corner);
    }

    pub(super) fn set_usage_corner(&mut self, paths: &Paths, on: bool) {
        self.usage_corner = on;
        if on && !self.usage.corner.is_initialized() {
            let path = std::env::var_os("PATH").unwrap_or_default();
            self.usage.corner = corner::Corner::new(paths, &path, false);
        }
    }

    pub(super) fn set_usage_corner_choice(&mut self, line: usize, choice: UsageCornerAgent) {
        self.usage.corner_choices[line] = Some(choice);
        self.usage.last_read = None;
    }

    pub fn start_usage(&mut self, paths: &Paths) {
        if let Some(loading) = &mut self.usage.loading {
            if loading.corner_only {
                // Finish the partial read before starting a full detail refresh.
                loading.pending_details = Some(paths.clone());
            }
        } else if !self.usage_working() {
            self.usage.reset_status = None;
            self.read_usage(paths, Instant::now());
        }
    }

    fn read_usage(&mut self, paths: &Paths, now: Instant) {
        self.begin_usage(usage::start(paths, usage::agents()), now, false);
    }

    fn begin_usage(&mut self, receiver: Receiver<AgentUsage>, now: Instant, corner_only: bool) {
        self.usage.loading = Some(Loading {
            receiver,
            received: Vec::new(),
            corner_only,
            pending_details: None,
        });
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
        let agents = self.usage.corner_agents();
        let selected = agents.into_iter().flatten();
        let count = selected.clone().count();
        if count != 0 {
            let corner_only = count < usage::agents().count();
            self.begin_usage(usage::start(paths, selected), now, corner_only);
        }
        None
    }

    pub(super) fn usage_shows_used(&self) -> bool {
        self.usage.show_used
    }

    pub(super) fn toggle_usage_mode(&mut self) -> Action {
        self.usage.show_used = !self.usage.show_used;
        Action::SaveUsageMode(self.usage.show_used)
    }

    fn usage_display(&self, used: u8) -> (u8, &'static str, Option<Color>) {
        let used = used.min(100);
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
            let receiver = usage::start(paths, usage::agents());
            self.begin_usage(receiver, Instant::now(), false);
            self.usage.resetting = None;
            return true;
        }
        let Some(loading) = &self.usage.loading else {
            return false;
        };
        match loading.receiver.try_recv() {
            Ok(row) => self.show_usage(row),
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => {
                let loading = self.usage.loading.take().expect("a read was running");
                if self.usage_corner {
                    let now = crate::now_ms() / 1000;
                    let mut changed = false;
                    for row in &self.usage.rows {
                        if loading.received.contains(&row.agent) {
                            changed |= self.usage.corner.record(row, now);
                        }
                    }
                    if changed {
                        // The footer can still show the new values if the optional cache fails.
                        let _ = self.usage.corner.save();
                    }
                }
                if let Some(paths) = loading.pending_details {
                    self.usage.reset_status = None;
                    self.read_usage(&paths, Instant::now());
                }
            }
        }
        true
    }

    pub fn show_usage(&mut self, row: AgentUsage) {
        if self.usage_corner {
            if let Some(loading) = &mut self.usage.loading {
                loading.received.push(row.agent);
            } else {
                self.usage.corner.record(&row, crate::now_ms() / 1000);
            }
        }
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
        let (percent, warning, accent) = self.usage_display(limit.used_percent);
        // Align the text on each side of the number independently so both the
        // percentage and the reset text stay in place when the mode changes.
        const FIELD: char = '\0';
        let left = text::usage_left(FIELD).get();
        let used = text::usage_used(FIELD).get();
        let remaining = left.split_once(FIELD).expect("remaining percentage field");
        let used = used.split_once(FIELD).expect("used percentage field");
        let (prefix, suffix) = if self.usage.show_used {
            used
        } else {
            remaining
        };
        let width = |part| Span::raw(part).width();
        let before = width(remaining.0).max(width(used.0)) - width(prefix);
        let after = width(remaining.1).max(width(used.1)) - width(suffix);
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
                format!(
                    "  {}{prefix}{percent:>3}{suffix}{warning}{}",
                    " ".repeat(before),
                    " ".repeat(after)
                ),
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
    use crate::{Catalog, Config, State};
    use ratatui::{backend::TestBackend, Terminal};
    use std::{fs, os::unix::fs::PermissionsExt, sync::mpsc};

    #[test]
    fn usage_detail_keeps_percentage_and_reset_columns_on_toggle() {
        use crate::i18n::Language;
        use unicode_width::UnicodeWidthStr;

        let home = std::path::PathBuf::from("/fixture");
        let paths = Paths::new(home.clone(), &home, &home);
        let mut app = App::new(Catalog::new(&paths, State::default(), vec![], vec![]), home);
        let limit = Limit {
            window: Window::Session,
            model: None,
            used_percent: 42,
            resets: Some(Reset::Text("10:00".into())),
        };
        for language in [Language::English, Language::TraditionalChinese] {
            language.show();
            let columns = |app: &App, percent: &str| {
                let line = app.limit_line(&limit);
                let rendered = line.to_string();
                let percentage = rendered.split_once(percent).unwrap().0.width();
                let reset = line.spans[..3].iter().map(Span::width).sum::<usize>() + 2;
                assert!(line.spans[3].content.contains("10:00"));
                (percentage, reset)
            };
            app.usage.show_used = false;
            let remaining = columns(&app, "58%");
            app.usage.show_used = true;
            assert_eq!(remaining, columns(&app, "42%"), "{language:?}");
        }
    }

    fn corner_app(paths: &Paths, enabled: bool) -> App {
        let mut app = App::new(
            Catalog::new(paths, State::default(), vec![], vec![]),
            paths.home.clone(),
        )
        .with_config(&Config {
            usage_corner: enabled,
            ..Config::default()
        });
        app.initialize_usage_corner(paths, paths.home.as_os_str());
        app
    }

    fn footer(app: &mut App) -> String {
        let mut terminal = Terminal::new(TestBackend::new(145, 12)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let buffer = terminal.backend().buffer();
        (10..12)
            .map(|y| {
                (0..145)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn corner_refresh(app: &mut App, rows: impl IntoIterator<Item = AgentUsage>) {
        let (sender, receiver) = mpsc::channel();
        app.begin_usage(receiver, Instant::now(), false);
        for row in rows {
            sender.send(row).unwrap();
            assert!(app.poll_usage());
        }
        drop(sender);
        assert!(app.poll_usage());
    }

    #[test]
    fn usage_corner_choices_keep_their_lines_and_ignore_unknown_names() {
        let dir = tempfile::tempdir_in(".").unwrap();
        let home = dir.path().to_path_buf();
        let paths = Paths::new(home.clone(), &home, &home);
        for binary in ["claude", "codex"] {
            fs::write(home.join(binary), "").unwrap();
        }
        fs::create_dir_all(paths.config_file.parent().unwrap()).unwrap();
        let cases = [
            ("", [Some(Agent::Claude), Some(Agent::Codex)]),
            (
                "usage_corner_first = \"codex\"\nusage_corner_second = \"claude\"\n",
                [Some(Agent::Codex), Some(Agent::Claude)],
            ),
            (
                "usage_corner_first = \"none\"\n",
                [None, Some(Agent::Codex)],
            ),
            (
                "usage_corner_first = \"codex\"\nusage_corner_second = \"codex\"\n",
                [Some(Agent::Codex), None],
            ),
            (
                "usage_corner_first = \"unknown\"\nusage_corner_second = \"gemini\"\n",
                [Some(Agent::Claude), Some(Agent::Codex)],
            ),
            (
                "usage_corner_first = \"none\"\nusage_corner_second = \"none\"\n",
                [None, None],
            ),
        ];
        for (contents, agents) in cases {
            fs::write(&paths.config_file, contents).unwrap();
            let config = Config::load(&paths).unwrap();
            let mut app = corner_app(&paths, true).with_config(&config);
            assert_eq!(app.usage.corner_agents(), agents);
            for (line, agent) in footer(&mut app).lines().zip(agents) {
                for supported in usage::agents() {
                    assert_eq!(line.contains(supported.name()), agent == Some(supported));
                }
                // Claude also keeps its Fable column while that limit is unread.
                let slots = match agent {
                    Some(Agent::Claude) => 3,
                    Some(_) => 2,
                    None => 0,
                };
                assert_eq!(line.matches("--%").count(), slots);
            }
            if agents == [None, None] {
                assert_eq!(app.refresh_usage_corner(&paths, Instant::now()), None);
                assert!(!app.usage_working());
            }
            assert_eq!(fs::read_to_string(&paths.config_file).unwrap(), contents);
        }
    }

    #[test]
    fn usage_corner_starts_in_place_and_remembers_successful_reads() {
        let dir = tempfile::tempdir_in(".").unwrap();
        let home = dir.path().to_path_buf();
        let paths = Paths::new(home.clone(), &home, &home);
        for binary in ["claude", "codex"] {
            fs::File::create(home.join(binary))
                .unwrap()
                .set_permissions(fs::Permissions::from_mode(0o700))
                .unwrap();
        }
        let cache = paths.data_dir.join("usage-corner.json");
        let now = crate::now_ms() / 1000;
        let success = |agent, resets_at| AgentUsage {
            agent,
            limits: Ok(Some(vec![
                Limit {
                    window: Window::Session,
                    model: None,
                    used_percent: 92,
                    resets: Some(Reset::At(resets_at)),
                },
                Limit {
                    window: Window::Week,
                    model: None,
                    used_percent: 20,
                    resets: Some(Reset::At(now + 120)),
                },
            ])),
            reset_credits: None,
        };
        let mut app = corner_app(&paths, true);
        let placeholder = footer(&mut app);
        assert_eq!(placeholder.matches("--%").count(), 5);
        assert!(!cache.exists());

        let (sender, receiver) = mpsc::channel();
        app.begin_usage(receiver, Instant::now(), false);
        sender.send(success(Agent::Codex, now + 60)).unwrap();
        assert!(app.poll_usage());
        assert_eq!(footer(&mut app), placeholder);
        sender.send(success(Agent::Claude, now + 60)).unwrap();
        drop(sender);
        while app.usage_working() {
            assert!(app.poll_usage());
        }
        let filled = footer(&mut app);
        assert_eq!(filled.matches("8% !!").count(), 2);
        assert_eq!(filled.matches("80%").count(), 2);
        // After a live read, Claude's missing Fable column reads Locked instead of --%.
        assert_eq!(filled.matches("Locked").count(), 1);
        for label in ["Claude", "Codex"] {
            assert_eq!(
                placeholder
                    .match_indices(label)
                    .map(|(x, _)| x)
                    .collect::<Vec<_>>(),
                filled
                    .match_indices(label)
                    .map(|(x, _)| x)
                    .collect::<Vec<_>>(),
            );
        }
        assert_eq!(
            fs::metadata(&cache).unwrap().permissions().mode() & 0o777,
            0o600
        );

        let mut app = corner_app(&paths, true);
        assert_eq!(footer(&mut app), filled);
        let mut swapped = corner_app(&paths, true).with_config(&Config {
            usage_corner_first: Some(UsageCornerAgent::Agent(Agent::Codex)),
            usage_corner_second: Some(UsageCornerAgent::Agent(Agent::Claude)),
            ..Config::default()
        });
        let swapped_footer = footer(&mut swapped);
        for (line, agent) in swapped_footer.lines().zip(["Codex", "Claude"]) {
            assert!(line.contains(agent) && line.contains("8% !!") && line.contains("80%"));
        }
        // A sentinel distinguishes leaving the file alone from rewriting it.
        fs::set_permissions(&cache, fs::Permissions::from_mode(0o640)).unwrap();
        corner_refresh(
            &mut app,
            [
                AgentUsage {
                    agent: Agent::Claude,
                    limits: Err("offline".into()),
                    reset_credits: None,
                },
                success(Agent::Codex, now + 60),
            ],
        );
        assert_eq!(footer(&mut app), filled);
        assert_eq!(
            fs::metadata(&cache).unwrap().permissions().mode() & 0o777,
            0o640
        );

        let mut disabled = corner_app(&paths, false);
        assert!(!footer(&mut disabled).contains("Claude"));
        assert_eq!(disabled.refresh_usage_corner(&paths, Instant::now()), None);
        assert!(!disabled.usage_working());
        corner_refresh(&mut disabled, [success(Agent::Claude, now - 60)]);
        assert_eq!(
            fs::metadata(&cache).unwrap().permissions().mode() & 0o777,
            0o640
        );
        assert_eq!(footer(&mut corner_app(&paths, true)), filled);

        corner_refresh(&mut app, [success(Agent::Claude, now - 60)]);
        assert_eq!(
            fs::metadata(&cache).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let stale = footer(&mut corner_app(&paths, true));
        // Only the expired session limit shows `--%`; Fable is known to be locked.
        assert_eq!(stale.matches("--%").count(), 1);
        assert_eq!(stale.matches("Locked").count(), 1);
        assert_eq!(stale.matches("80%").count(), 2);
        fs::write(cache, "bad json").unwrap();
        assert_eq!(footer(&mut corner_app(&paths, true)), placeholder);
    }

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
