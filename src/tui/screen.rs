use std::path::Path;

use ratatui::{
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, Clear, List, ListItem, ListState, Paragraph, Wrap},
    Frame,
};

use super::{browser::FolderBrowser, keys::Keymap};
use super::{row_title, App, DeleteKind, Focus, InputKind, Menu, Program, Row, View};
use crate::i18n::text;
use crate::{schedules::Schedule, Role};

/// Colors the key of each `key label` hint so a key such as `/` cannot be
/// read as a separator between labels.
fn key_hints<'a>(text: &'a str, keys: &Keymap) -> Vec<Line<'a>> {
    let key = Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD);
    text.lines()
        .map(|mut rest| {
            let mut spans = Vec::new();
            while !rest.is_empty() {
                let sep = [
                    rest.find("  ").map(|i| (i, 2)),
                    rest.find('　').map(|i| (i, 3)),
                ]
                .into_iter()
                .flatten()
                .min();
                let (group, sep, next) = match sep {
                    Some((i, n)) => (&rest[..i], &rest[i..i + n], &rest[i + n..]),
                    None => (rest, "", ""),
                };
                let hint = group
                    .strip_prefix("< > ")
                    .map(|label| ("< >", label))
                    .or_else(|| group.split_once(' '));
                match hint {
                    Some((k, label)) => {
                        spans.push(Span::styled(keys.hint(k), key));
                        spans.push(Span::raw(" "));
                        spans.push(Span::raw(label));
                    }
                    None => spans.push(Span::raw(group)),
                }
                if !sep.is_empty() {
                    spans.push(Span::raw(sep));
                }
                rest = next;
            }
            Line::from(spans)
        })
        .collect()
}

impl App {
    pub(super) fn regions(&self, area: Rect) -> [Rect; 3] {
        Layout::vertical([
            Constraint::Length(2),
            Constraint::Min(0),
            Constraint::Length(2 + u16::from(self.status.is_some())),
        ])
        .areas(area)
    }

    pub fn panes(&self, area: Rect) -> (Rect, Rect) {
        self.split_panes(self.regions(area)[1])
    }

    fn split_panes(&self, body: Rect) -> (Rect, Rect) {
        let width = ((u32::from(body.width) * u32::from(self.list_percent) + 50) / 100) as u16;
        (
            Rect::new(body.x, body.y, width, body.height),
            Rect::new(body.x + width, body.y, body.width - width, body.height),
        )
    }

    pub(super) fn pane_block(&self, title: &'static str, right: bool) -> Block<'static> {
        Block::bordered().title(title).border_style(Style::new().fg(
            if right == (self.focus != Focus::List) {
                Color::Cyan
            } else {
                Color::DarkGray
            },
        ))
    }

    pub(super) fn render(&mut self, frame: &mut Frame<'_>, list_state: &mut ListState) {
        let area = frame.area();
        if let Some(Menu::BrowseFolders(browser)) = &mut self.menu {
            Self::render_browser(frame, area, browser, &self.home, &self.keys);
            return;
        }
        let [header, body, footer] = self.regions(area);
        let (list, preview) = self.split_panes(body);
        self.page_height = usize::from(body.height.saturating_sub(2));
        let search = if self.full_text {
            text::FULL_TEXT.get()
        } else {
            text::TITLE_FOLDER.get()
        };
        let query = if self.editing || !self.query.is_empty() {
            text::search(search, &self.query, if self.editing { "▏" } else { "" }).get()
        } else {
            text::search_scope(search).get()
        };
        frame.render_widget(
            Paragraph::new(vec![
                Line::from("sheepdg").bold(),
                Line::from(query).style(if self.editing {
                    Style::new().fg(Color::Yellow)
                } else {
                    Style::default()
                }),
            ]),
            header,
        );

        if matches!(self.view, View::Conversations) {
            let rows = self.rows();
            list_state.select((!rows.is_empty()).then_some(self.selected));
            let items = rows
                .iter()
                .map(|row| ListItem::new(self.row_label(row)))
                .collect();
            self.render_list(
                frame,
                list,
                list_state,
                text::CONVERSATIONS.get(),
                items,
                if self.query.trim().is_empty() {
                    text::NO_CONVERSATIONS.get()
                } else {
                    text::NO_MATCHES.get()
                },
            );
            if let Some(live) = &self.live {
                live.render(
                    frame,
                    preview,
                    self.pane_block("", true),
                    self.focus == Focus::Terminal,
                );
            } else if !preview.is_empty() {
                self.preview_back = self.render_preview(frame, preview, rows.get(self.selected));
            }
        } else if matches!(self.view, View::Usage) {
            self.render_usage(frame, body);
        } else if matches!(self.view, View::Keys) {
            self.render_view(frame, body, list_state);
        } else {
            self.render_view(frame, list, list_state);
            self.render_preview(frame, preview, None);
        }

        let mut list_keys = text::LIST_HINT.get().to_owned();
        let mut narrow_keys = text::NARROW_LIST_HINT.get().to_owned();
        if matches!(self.selected(), Some(Row::Conversation { entry }) if entry.child_count > 0) {
            for keys in [&mut list_keys, &mut narrow_keys] {
                keys.insert_str(0, text::TREE_HINT.get());
            }
        }
        let keys = if self.focus == Focus::Terminal {
            text::TERMINAL_HINT.get()
        } else if self.editing {
            text::SEARCH_HINT.get()
        } else if matches!(self.menu, Some(Menu::Input(..))) {
            text::INPUT_HINT.get()
        } else if self.menu.is_some() {
            text::MENU_HINT.get()
        } else if !matches!(self.view, View::Conversations) {
            if matches!(self.view, View::Usage) {
                text::USAGE_HINT.get()
            } else if matches!(self.view, View::Keys) {
                self.key_page_hint()
            } else {
                text::VIEW_HINT.get()
            }
        } else if usize::from(area.width) >= 75.max(Line::from(list_keys.as_str()).width()) {
            &list_keys
        } else {
            &narrow_keys
        };
        let mut lines = Vec::new();
        if let Some(message) = &self.status {
            lines.push(Line::from(message.lines().next().unwrap_or_default()).yellow());
        }
        if self.focus == Focus::Terminal {
            lines.push(Line::from(keys));
        } else {
            lines.extend(key_hints(keys, &self.keys));
        }
        lines.extend(key_hints(
            if self.focus == Focus::Terminal {
                text::FOCUS_HINT.get()
            } else if self.editing || matches!(self.menu, Some(Menu::Input(..))) {
                text::TEXT_FOOTER_HINT.get()
            } else {
                text::FOOTER_HINT.get()
            },
            &self.keys,
        ));
        frame.render_widget(Paragraph::new(lines), footer);

        if let Some(menu) = &self.menu {
            let area = if matches!(self.view, View::Usage) {
                body
            } else {
                list
            };
            self.render_menu(frame, area, menu);
        }
    }

    fn render_view(&self, frame: &mut Frame<'_>, body: Rect, state: &mut ListState) {
        let (title, empty, items): (_, _, Vec<_>) = match self.view {
            View::HiddenFolders => (
                text::HIDDEN_FOLDERS.get(),
                text::NO_HIDDEN_FOLDERS.get(),
                self.catalog
                    .hidden_folders()
                    .map(|folder| ListItem::new(Self::folder_name(folder, &self.home)))
                    .collect(),
            ),
            View::Trash => (
                text::TRASH.get(),
                text::EMPTY_TRASH.get(),
                self.catalog
                    .trash()
                    .into_iter()
                    .map(|row| {
                        let date = chrono::DateTime::from_timestamp_millis(row.deleted_at)
                            .map_or_else(
                                || text::UNKNOWN_DATE.get().to_owned(),
                                |at| {
                                    at.with_timezone(&local_offset(at.timestamp()))
                                        .format("%Y-%m-%d")
                                        .to_string()
                                },
                            );
                        ListItem::new(format!(
                            "{date} [{}] {}",
                            row.key.agent.name(),
                            row.title
                                .unwrap_or(&row.key.id)
                                .lines()
                                .next()
                                .unwrap_or_default()
                        ))
                    })
                    .collect(),
            ),
            View::Keys => (text::KEYS_TITLE.get(), "", self.key_items(state)),
            View::Conversations | View::Schedules | View::Usage => return,
        };
        state.select((!items.is_empty()).then_some(self.view_selected));
        self.render_list(frame, body, state, title, items, empty);
    }

    pub(super) fn schedule_panes(&self, body: Rect) -> (Rect, Rect) {
        let details_height = if self.schedules.is_empty() {
            0
        } else if self.schedule_log.is_some() {
            // Leave a few rows of the list above the log.
            body.height.saturating_sub(6).max(8).min(body.height)
        } else {
            body.height.saturating_sub(3).min(8)
        };
        let [list, details] =
            Layout::vertical([Constraint::Min(0), Constraint::Length(details_height)]).areas(body);
        (list, details)
    }

    pub(super) fn render_schedules(&mut self, frame: &mut Frame<'_>, state: &mut ListState) {
        let area = frame.area();
        let [header, body, footer] = self.regions(area);
        let (list, details) = self.schedule_panes(body);
        self.page_height = usize::from(list.height.saturating_sub(2));
        frame.render_widget(Line::from("sheepdg").bold(), header);

        let items = self
            .schedules
            .iter()
            .map(|row| {
                let (rule, last, next, folder) = Self::schedule_values(row);
                ListItem::new(format!(
                    "{} · {} · {rule} · {last} / {next} · {folder}",
                    row.name.lines().next().unwrap_or_default(),
                    self.schedule_status(row),
                ))
            })
            .collect();
        let selected = self.schedules.get(self.view_selected);
        state.select(selected.map(|_| self.view_selected));
        self.render_list(
            frame,
            list,
            state,
            text::SCHEDULES.get(),
            items,
            text::NO_SCHEDULES.get(),
        );
        let log = self
            .schedule_log
            .as_ref()
            .filter(|(key, _)| selected.is_some_and(|row| row.key == *key));
        if let Some((_, log)) = log {
            let lines: Vec<_> = if log.is_empty() {
                vec![Line::from(text::NO_SCHEDULE_LOG.get())]
            } else {
                log.iter().map(|line| Line::from(line.as_str())).collect()
            };
            let paragraph = Paragraph::new(lines)
                .block(self.pane_block(text::SCHEDULE_LOG.get(), true))
                .wrap(Wrap { trim: false });
            let bottom = paragraph
                .line_count(details.width.saturating_sub(2))
                .saturating_sub(usize::from(details.height));
            frame.render_widget(paragraph.scroll((bottom as u16, 0)), details);
        } else if let Some(row) = selected {
            let (rule, last, next, folder) = Self::schedule_values(row);
            let lines = [
                Line::from(format!("{} · {}", row.name, self.schedule_status(row))).bold(),
                Line::from(format!("{}  {rule}", text::SCHEDULE_RULE.get())),
                Line::from(format!("{}  {last}", text::SCHEDULE_LAST_RUN.get())),
                Line::from(format!("{}  {next}", text::SCHEDULE_NEXT_RUN.get())),
                Line::from(format!("{}  {folder}", text::SCHEDULE_FOLDER.get())),
            ];
            frame.render_widget(
                Paragraph::new(lines.to_vec())
                    .block(self.pane_block(text::SCHEDULE_DETAILS.get(), true))
                    .wrap(Wrap { trim: true }),
                details,
            );
        }

        let mut lines = Vec::new();
        if let Some(message) = &self.status {
            lines.push(Line::from(message.lines().next().unwrap_or_default()).yellow());
        }
        let hint = if self.menu.is_some() {
            text::MENU_HINT
        } else {
            text::SCHEDULE_HINT
        };
        lines.extend(key_hints(hint.get(), &self.keys));
        lines.extend(key_hints(text::SCHEDULE_FOOTER.get(), &self.keys));
        frame.render_widget(Paragraph::new(lines), footer);

        if let Some(menu) = &self.menu {
            self.render_menu(frame, body, menu);
        }
    }

    fn schedule_status(&self, row: &Schedule) -> String {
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

    fn schedule_values(row: &Schedule) -> (String, String, String, String) {
        let date = |value: Option<i64>| {
            value
                .and_then(chrono::DateTime::from_timestamp_millis)
                .map_or_else(
                    || "—".into(),
                    |at| {
                        at.with_timezone(&local_offset(at.timestamp()))
                            .format("%Y-%m-%d %H:%M")
                            .to_string()
                    },
                )
        };
        (
            row.rule.as_ref().map_or_else(
                || "—".into(),
                |rule| rule.lines().collect::<Vec<_>>().join(" "),
            ),
            date(row.last_run_ms),
            date(row.next_run_ms),
            row.folder.clone().unwrap_or_else(|| "—".into()),
        )
    }

    fn render_list(
        &self,
        frame: &mut Frame<'_>,
        area: Rect,
        state: &mut ListState,
        title: &'static str,
        items: Vec<ListItem<'_>>,
        empty: &str,
    ) {
        let block = self.pane_block(title, false);
        if items.is_empty() {
            frame.render_widget(Paragraph::new(empty).block(block), area);
        } else {
            frame.render_stateful_widget(
                List::new(items)
                    .block(block)
                    .highlight_symbol("› ")
                    .highlight_spacing(ratatui::widgets::HighlightSpacing::Always)
                    .highlight_style(
                        Style::new()
                            .fg(Color::Cyan)
                            .add_modifier(Modifier::REVERSED),
                    ),
                area,
                state,
            );
        }
    }

    fn render_preview(&self, frame: &mut Frame<'_>, preview: Rect, row: Option<&Row<'_>>) -> usize {
        let hit = match row {
            Some(Row::Conversation { entry }) => self.matched_snippet(entry),
            _ => None,
        };
        let messages = self.preview.as_ref().map_or(&[][..], |(_, _, rows)| rows);
        let text = match (hit, row) {
            (Some(hit), _) => vec![Line::from(text::SEARCH_MATCH.get()).bold(), Line::from(hit)],
            (None, Some(Row::Conversation { entry })) if !messages.is_empty() => {
                let mut lines = Vec::new();
                for message in messages {
                    let role = match message.role {
                        Role::User => text::YOU.get(),
                        Role::Assistant => entry.conversation.agent.name(),
                    };
                    lines.push(Line::from(role).bold());
                    lines.extend(message.text.lines().map(Line::from));
                    lines.push(Line::default());
                }
                lines.pop();
                lines
            }
            (None, Some(Row::Conversation { .. })) => {
                vec![Line::from(text::NO_PREVIEW.get())]
            }
            _ => vec![Line::from(text::SELECT_CONVERSATION.get())],
        };
        let paragraph = Paragraph::new(text)
            .block(self.pane_block(text::PREVIEW.get(), true))
            .wrap(Wrap { trim: false });
        let offset = paragraph
            .line_count(preview.width.saturating_sub(2))
            .saturating_sub(usize::from(preview.height));
        let back = self.preview_back.min(offset);
        frame.render_widget(
            paragraph.scroll(((offset - back).min(usize::from(u16::MAX)) as u16, 0)),
            preview,
        );
        back
    }

    fn folder_name(folder: &Path, home: &Path) -> String {
        match folder.strip_prefix(home) {
            Ok(relative) if relative.as_os_str().is_empty() => "~".into(),
            Ok(relative) => format!("~/{}", relative.display()),
            Err(_) => folder.display().to_string(),
        }
    }

    fn row_label(&self, row: &Row<'_>) -> String {
        match row {
            Row::Folder(folder) => {
                let name = Self::folder_name(folder, &self.home);
                if self.catalog.pinned(folder) {
                    format!("{name} ◆")
                } else {
                    name
                }
            }
            Row::Conversation { entry } => format!(
                "  {}{}{}[{}] {}",
                "  ".repeat(entry.depth),
                match (entry.child_count, entry.expanded) {
                    (0, _) => String::new(),
                    (count, true) => format!("▾{count} "),
                    (count, false) => format!("▸{count} "),
                },
                if entry.any_running() { "● " } else { "" },
                if entry.conversation.subagent {
                    text::SUBAGENT.get()
                } else {
                    entry.conversation.agent.name()
                },
                row_title(entry).lines().next().unwrap_or_default(),
            ),
            Row::Shell { terminal, .. } => {
                format!("  ● [{}] {}", text::SHELL.get(), terminal.shell_label(),)
            }
            Row::More {
                count, expanded, ..
            } => {
                if *expanded {
                    text::COLLAPSE.get().into()
                } else {
                    text::more(count).get()
                }
            }
        }
    }

    fn render_browser(
        frame: &mut Frame<'_>,
        area: Rect,
        browser: &mut FolderBrowser,
        home: &Path,
        keymap: &Keymap,
    ) {
        let search_height = u16::from(browser.search_prompt.is_some());
        let keys = if browser.search_prompt.is_some() {
            text::BROWSER_SEARCH_KEYS
        } else {
            text::BROWSER_HINT
        };
        let hints = Paragraph::new(key_hints(keys.get(), keymap)).wrap(Wrap { trim: true });
        let hint_height = hints
            .line_count(area.width)
            .min(usize::from(area.height.saturating_sub(4 + search_height)));
        let [header, body, footer, prompt_area] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Min(0),
            Constraint::Length(hint_height as u16),
            Constraint::Length(search_height),
        ])
        .areas(area);
        frame.render_widget(Line::from(text::OPEN_FOLDER.get().trim()).bold(), header);
        frame.render_widget(hints, footer);

        let path = Self::folder_name(&browser.directory, home).replace(char::is_control, "�");
        let block = Block::bordered().title(format!(" {path} "));
        let list_area = block.inner(body);
        frame.render_widget(block, body);
        if let Some(prompt) = &browser.search_prompt {
            let query = prompt.display(prompt_area.width.saturating_sub(1));
            frame.render_widget(Line::from(format!("/{query}")).yellow(), prompt_area);
        }

        browser.page_height = usize::from(list_area.height);
        let entries = browser.entries();
        if entries.len() == 0 {
            let message = if browser.unreadable {
                text::BROWSER_UNREADABLE
            } else {
                text::BROWSER_EMPTY
            };
            frame.render_widget(Line::from(message.get()).yellow(), list_area);
        } else {
            let list = List::new(
                entries.map(|name| name.to_string_lossy().replace(char::is_control, "�")),
            )
            .highlight_symbol("› ")
            .highlight_style(Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD));
            frame.render_stateful_widget(list, list_area, &mut browser.list);
        }
    }

    fn render_menu(&self, frame: &mut Frame<'_>, area: Rect, menu: &Menu) {
        let width = 46.min(area.width);
        let (title, context, mut lines) = match menu {
            Menu::BrowseFolders(_) => return,
            Menu::Conversation(_, title, running) => {
                let label = if *running {
                    text::CONNECT_OPTION.get()
                } else {
                    text::RESUME_OPTION.get()
                };
                (
                    text::CONVERSATION_MENU.get(),
                    title.lines().next().unwrap_or_default().to_owned(),
                    vec![
                        Line::from(label),
                        Line::from(text::RENAME_OPTION.get()),
                        Line::from(text::TRASH_OPTION.get()),
                        Line::from(text::CONVERSATION_MANAGE_OPTION.get()),
                    ],
                )
            }
            Menu::Shell(terminal) => (
                text::SHELL_MENU.get(),
                terminal.name.clone(),
                vec![
                    Line::from(text::FOCUS_SHELL_OPTION.get()),
                    Line::from(text::CLOSE_SHELL_OPTION.get()),
                ],
            ),
            Menu::ConfirmCloseShell(terminal) => (
                text::CONFIRM_CLOSE_SHELL.get(),
                terminal.name.clone(),
                vec![
                    Line::from(text::CLOSE_SHELL_WARNING.get()).fg(Color::Yellow),
                    Line::from(text::CONFIRM_OPTION.get()),
                ],
            ),
            Menu::Folder(folder) => (
                text::FOLDER_MENU.get(),
                Self::folder_name(folder, &self.home),
                vec![
                    Line::from(text::NEW_OPTION.get()),
                    Line::from(if self.catalog.pinned(folder) {
                        text::UNPIN_OPTION.get()
                    } else {
                        text::PIN_OPTION.get()
                    }),
                    Line::from(text::HIDE_OPTION.get()),
                    Line::from(text::FOLDER_MANAGE_OPTION.get()),
                ],
            ),
            Menu::Schedule(_, name, enabled) => {
                let toggle = enabled.map(|enabled| {
                    Line::from(
                        if enabled {
                            text::SCHEDULE_PAUSE_OPTION
                        } else {
                            text::SCHEDULE_ENABLE_OPTION
                        }
                        .get(),
                    )
                });
                (
                    text::SCHEDULE_ACTIONS.get(),
                    name.lines().next().unwrap_or_default().to_owned(),
                    toggle
                        .into_iter()
                        .chain(text::SCHEDULE_OPTIONS.get().lines().map(Line::from))
                        .collect(),
                )
            }
            Menu::Trashed(_, title, _) => (
                text::TRASH_MENU.get(),
                title.lines().next().unwrap_or_default().to_owned(),
                vec![
                    Line::from(text::RESTORE_OPTION.get()),
                    Line::from(text::PURGE_OPTION.get()),
                ],
            ),
            Menu::ConfirmDelete(_, title, running, kind) => {
                let (heading, warning) = match kind {
                    DeleteKind::Trash => (text::CONFIRM_TRASH.get(), text::TRASH_WARNING.get()),
                    DeleteKind::Permanent => (text::CONFIRM_PURGE.get(), text::PURGE_WARNING.get()),
                };
                let mut lines: Vec<_> = warning.lines().map(Line::from).collect();
                if *running {
                    lines.push(Line::from(text::CLOSE_WARNING.get()).fg(Color::Yellow));
                }
                lines.push(Line::from(text::CONFIRM_OPTION.get()));
                (
                    heading,
                    title.lines().next().unwrap_or_default().to_owned(),
                    lines,
                )
            }
            Menu::Manage => (
                text::MANAGE_MENU.get(),
                String::new(),
                vec![
                    Line::from(text::OPEN_FOLDER_OPTION.get()),
                    Line::from(text::HIDDEN_FOLDERS_OPTION.get()),
                    Line::from(text::OPEN_TRASH_OPTION.get()),
                    Line::from(text::KEYS_OPTION.get()),
                    Line::from(text::CLOSE_IDLE_OPTION.get()),
                    Line::from(
                        if self.keep_awake {
                            text::KEEP_AWAKE_ON
                        } else {
                            text::KEEP_AWAKE_OFF
                        }
                        .get(),
                    ),
                    Line::from(text::LANGUAGE_OPTION.get()),
                ],
            ),
            Menu::ConfirmCloseIdle(idle) => (
                text::CONFIRM_CLOSE_IDLE.get(),
                text::close_idle_count(idle.len()).get(),
                text::CLOSE_IDLE_NOTE
                    .get()
                    .lines()
                    .map(Line::from)
                    .collect(),
            ),
            Menu::Key(shortcut) => (
                text::KEY_MENU_TITLE.get(),
                shortcut.description().into(),
                text::KEY_OPTIONS.get().lines().map(Line::from).collect(),
            ),
            Menu::KeyConflict(conflict) => {
                let (message, lines) = self.conflict_lines(conflict);
                (text::KEY_CONFLICT.get(), message, lines)
            }
            Menu::ResetKeys => (
                text::RESET_KEYS.get(),
                text::RESET_KEYS_NOTE.get().into(),
                vec![Line::from(text::RESET_KEYS_CONFIRM.get())],
            ),
            Menu::ConfirmUsageReset(agent) => {
                let (title, lines) = self.usage_reset_confirmation(*agent);
                (title, String::new(), lines)
            }
            Menu::Input(InputKind::OpenFolder, input) => (
                text::OPEN_FOLDER.get(),
                input.display(width.saturating_sub(2)),
                vec![Line::from(text::OPEN_FOLDER_HINT.get())],
            ),
            Menu::Input(InputKind::ScheduleTime(_), input) => (
                text::SCHEDULE_TIME.get(),
                input.display(width.saturating_sub(2)),
                text::SCHEDULE_TIME_NOTE
                    .get()
                    .lines()
                    .map(Line::from)
                    .collect(),
            ),
            Menu::Input(InputKind::Rename(_), input) => (
                text::RENAME.get(),
                input.display(width.saturating_sub(2)),
                vec![Line::from(text::RENAME_HINT.get())],
            ),
            Menu::New(folder) => (
                text::NEW_CONVERSATION.get(),
                Self::folder_name(folder, &self.home),
                Program::all()
                    .iter()
                    .enumerate()
                    .map(|(i, program)| Line::from(format!("{}  {}", i + 1, program.label())))
                    .collect(),
            ),
        };
        if !context.is_empty() {
            lines.insert(0, Line::from(context).bold());
        }
        if !matches!(menu, Menu::Input(..)) {
            lines.push(Line::from(text::CANCEL_OPTION.get()));
        }
        let mut paragraph = Paragraph::new(lines);
        if matches!(menu, Menu::ConfirmUsageReset(_)) {
            paragraph = paragraph.wrap(Wrap { trim: true });
        }
        let height = (paragraph.line_count(width.saturating_sub(2)) + 2)
            .min(usize::from(area.height)) as u16;
        let menu_area = Rect::new(
            area.x + (area.width - width) / 2,
            area.y + (area.height - height) / 2,
            width,
            height,
        );
        frame.render_widget(Clear, menu_area);
        let block = Block::bordered();
        let block = if title.is_empty() {
            block
        } else {
            block.title(title)
        };
        frame.render_widget(paragraph.block(block), menu_area);
    }
}

impl super::TextInput {
    fn display(&self, width: u16) -> String {
        let before = &self.value[..self.cursor];
        let mut start = self.cursor;
        let mut used = 1;
        for (at, ch) in before.char_indices().rev() {
            used += Line::from(ch.to_string()).width();
            if used > usize::from(width) {
                break;
            }
            start = at;
        }
        format!("{}▏{}", &before[start..], &self.value[self.cursor..])
    }
}

pub(super) fn local_time(secs: i64) -> String {
    chrono::DateTime::from_timestamp(secs, 0).map_or_else(String::new, |at| {
        at.with_timezone(&local_offset(secs))
            .format("%b %-d, %H:%M")
            .to_string()
    })
}

/// The local UTC offset at `secs`, from the C library's time zone rules.
/// Used instead of `chrono::Local`, which links CoreFoundation on macOS and
/// keeps the macOS release from being cross-compiled on Linux.
fn local_offset(secs: i64) -> chrono::FixedOffset {
    let utc = chrono::FixedOffset::east_opt(0).expect("zero offset is valid");
    // time_t is 64-bit on every target sheepdg ships for.
    let time = secs as libc::time_t;
    let mut tm = std::mem::MaybeUninit::<libc::tm>::zeroed();
    // SAFETY: both pointers are valid for the call; localtime_r is the
    // thread-safe variant and writes only into `tm`.
    let filled = unsafe { !libc::localtime_r(&time, tm.as_mut_ptr()).is_null() };
    if !filled {
        return utc;
    }
    // SAFETY: localtime_r returned non-null, so it initialised `tm`.
    let gmtoff = unsafe { tm.assume_init() }.tm_gmtoff;
    i32::try_from(gmtoff)
        .ok()
        .and_then(chrono::FixedOffset::east_opt)
        .unwrap_or(utc)
}

#[cfg(test)]
mod tests {
    use chrono::{Offset, TimeZone};

    #[test]
    fn local_offset_matches_chrono_local() {
        // Every 6 hours from 2000 to 2040 crosses each DST change in any zone.
        for secs in (946_684_800_i64..2_208_988_800).step_by(6 * 3600) {
            let expected = chrono::Local.timestamp_opt(secs, 0).unwrap().offset().fix();
            assert_eq!(super::local_offset(secs), expected, "at {secs}");
        }
    }
}
