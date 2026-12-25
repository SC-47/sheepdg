use std::path::Path;

use ratatui::{
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, Clear, List, ListItem, ListState, Paragraph, Wrap},
    Frame,
};

use super::{agent_name, row_title, App, DeleteKind, Focus, InputKind, Menu, Program, Row, View};
use super::{
    browser::FolderBrowser,
    keys::{Keymap, Shortcut},
};
use crate::i18n::text;
use crate::{
    schedules::{Schedule, ScheduleKey},
    Role,
};

/// Colors the key of each `key label` hint so a key such as `/` cannot be
/// read as a separator between labels.
fn key_hints<'a>(text: &'a str, keys: &Keymap, language: crate::i18n::Language) -> Vec<Line<'a>> {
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
                        spans.push(Span::styled(keys.hint(k, language), key));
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
        if self.focus == Focus::Preview {
            return (Rect::new(body.x, body.y, 0, body.height), body);
        }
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
            Self::render_browser(frame, area, browser, self.language, &self.home, &self.keys);
            return;
        }
        let [header, body, footer] = self.regions(area);
        let (list, preview) = self.split_panes(body);
        self.page_height = usize::from(body.height.saturating_sub(2));
        let search = if self.full_text {
            text::FULL_TEXT.get(self.language)
        } else {
            text::TITLE_FOLDER.get(self.language)
        };
        let mut query = if self.editing || !self.query.is_empty() {
            text::search(search, &self.query, if self.editing { "▏" } else { "" })
                .get(self.language)
        } else {
            text::search_scope(search).get(self.language)
        };
        if self.regex || self.editing {
            query.push_str(if self.regex {
                text::REGEX_ON.get(self.language)
            } else {
                text::REGEX_OFF.get(self.language)
            });
        }
        let mut heading = String::from("sheepdg");
        if self.regex && !self.query.trim().is_empty() && self.matcher.is_none() {
            heading.push_str("  ·  ");
            heading.push_str(text::INVALID_REGEX.get(self.language));
        }
        let description_active =
            self.description.is_some() && matches!(self.view, View::Conversations);
        if let Some(line) = self.description_line().filter(|_| description_active) {
            query = line;
        }
        frame.render_widget(
            Paragraph::new(vec![
                Line::from(heading).bold(),
                Line::from(query).style(if self.editing || description_active {
                    Style::new().fg(Color::Yellow)
                } else {
                    Style::default()
                }),
            ]),
            header,
        );

        if self.focus == Focus::Preview {
            let selected = self.selected();
            self.preview_back = self.render_preview(frame, preview, selected.as_ref());
        } else if matches!(self.view, View::Conversations) {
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
                text::CONVERSATIONS.get(self.language),
                items,
                if matches!(self.description, Some(super::Description::Results { .. })) {
                    text::NO_MATCHES.get(self.language)
                } else if self.query.trim().is_empty() {
                    text::NO_CONVERSATIONS.get(self.language)
                } else {
                    text::NO_MATCHES.get(self.language)
                },
            );
            if let Some(live) = &self.live {
                live.render(frame, preview, self.pane_block("", true), self.language);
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

        let mut list_keys = text::LIST_HINT.get(self.language).to_owned();
        let mut narrow_keys = text::NARROW_LIST_HINT.get(self.language).to_owned();
        if matches!(self.selected(), Some(Row::Conversation { entry }) if entry.child_count > 0) {
            for keys in [&mut list_keys, &mut narrow_keys] {
                keys.insert_str(0, text::TREE_HINT.get(self.language));
            }
        }
        let keys = if self.focus == Focus::Terminal {
            text::TERMINAL_HINT.get(self.language)
        } else if self.focus == Focus::Preview {
            text::PREVIEW_HINT.get(self.language)
        } else if matches!(self.description, Some(super::Description::Input(_))) {
            text::DESCRIPTION_INPUT_HINT.get(self.language)
        } else if self.description_working() && self.menu.is_none() {
            text::DESCRIPTION_WORKING_HINT.get(self.language)
        } else if self.editing {
            text::SEARCH_HINT.get(self.language)
        } else if matches!(self.menu, Some(Menu::Input(..))) {
            text::INPUT_HINT.get(self.language)
        } else if self.menu.is_some() {
            text::MENU_HINT.get(self.language)
        } else if !matches!(self.view, View::Conversations) {
            if matches!(self.view, View::Usage) {
                text::USAGE_HINT.get(self.language)
            } else if matches!(self.view, View::Keys) {
                self.key_page_hint()
            } else {
                text::VIEW_HINT.get(self.language)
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
            lines.extend(key_hints(keys, &self.keys, self.language));
        }
        lines.extend(key_hints(
            if self.focus == Focus::Terminal {
                text::FOCUS_HINT.get(self.language)
            } else if self.language_shortcut_available() {
                text::LIST_FOOTER_HINT.get(self.language)
            } else if self.editing
                || matches!(self.menu, Some(Menu::Input(..)))
                || matches!(self.description, Some(super::Description::Input(_)))
            {
                text::TEXT_FOOTER_HINT.get(self.language)
            } else {
                text::FOOTER_HINT.get(self.language)
            },
            &self.keys,
            self.language,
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
        if let Some(scroll) = self.help_scroll {
            self.page_height = usize::from(area.height.saturating_sub(2));
            self.help_scroll = Some(self.render_help(frame, area, scroll));
        }
    }

    fn render_help(&self, frame: &mut Frame<'_>, area: Rect, scroll: usize) -> usize {
        let width = area.width.min(78);
        let area = Rect::new(
            area.x + (area.width - width) / 2,
            area.y,
            width,
            area.height,
        );
        let close_keys = [Shortcut::Escape, Shortcut::Quit, Shortcut::Help]
            .map(|shortcut| self.keys.label(shortcut, self.language))
            .join(" / ");
        let block = Block::bordered()
            .title(text::HELP_TITLE.get(self.language))
            .title_bottom(Line::from(format!(
                " {close_keys} {} ",
                text::HELP_CLOSE.get(self.language)
            )));
        let inner = block.inner(area);
        let lines: Vec<_> = self
            .keys
            .help_lines(self.language)
            .map(|(keys, action)| {
                Line::from(vec![
                    Span::styled(keys, Style::new().fg(Color::Cyan).bold()),
                    Span::raw("  "),
                    Span::raw(action),
                ])
            })
            .collect();
        let paragraph = Paragraph::new(lines).wrap(Wrap { trim: true });
        let scroll = scroll.min(
            paragraph
                .line_count(inner.width)
                .saturating_sub(usize::from(inner.height)),
        );
        frame.render_widget(Clear, area);
        frame.render_widget(block, area);
        frame.render_widget(paragraph.scroll((scroll as u16, 0)), inner);
        scroll
    }

    fn render_view(&self, frame: &mut Frame<'_>, body: Rect, state: &mut ListState) {
        let (title, empty, items): (_, _, Vec<_>) = match self.view {
            View::HiddenFolders => (
                text::HIDDEN_FOLDERS.get(self.language),
                text::NO_HIDDEN_FOLDERS.get(self.language),
                self.catalog
                    .hidden_folders()
                    .map(|folder| ListItem::new(Self::folder_name(folder, &self.home)))
                    .collect(),
            ),
            View::Trash => (
                text::TRASH.get(self.language),
                text::EMPTY_TRASH.get(self.language),
                self.catalog
                    .trash()
                    .into_iter()
                    .map(|row| {
                        let date = chrono::DateTime::from_timestamp_millis(row.deleted_at)
                            .map_or_else(
                                || text::UNKNOWN_DATE.get(self.language).to_owned(),
                                |at| {
                                    at.with_timezone(&local_offset(at.timestamp()))
                                        .format("%Y-%m-%d")
                                        .to_string()
                                },
                            );
                        ListItem::new(format!(
                            "{date} [{}] {}",
                            agent_name(row.key.agent, self.language),
                            row.title
                                .unwrap_or(&row.key.id)
                                .lines()
                                .next()
                                .unwrap_or_default()
                        ))
                    })
                    .collect(),
            ),
            View::Keys => (
                text::KEYS_TITLE.get(self.language),
                "",
                self.key_items(state),
            ),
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
        let language = self.language;
        frame.render_widget(
            Paragraph::new(text::SCHEDULE_RESTART.get(language)).wrap(Wrap { trim: true }),
            header,
        );

        let items = self
            .schedules
            .iter()
            .map(|row| {
                let (rule, last, next, cwds) = Self::schedule_values(row);
                ListItem::new(format!(
                    "[{}] {} · {} · {rule} · {last} / {next} · {cwds}",
                    schedule_source(&row.key, language),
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
            text::SCHEDULES.get(language),
            items,
            text::NO_SCHEDULES.get(language),
        );
        let log = self
            .schedule_log
            .as_ref()
            .filter(|(key, _)| selected.is_some_and(|row| row.key == *key));
        if let Some((_, log)) = log {
            let lines: Vec<_> = if log.is_empty() {
                vec![Line::from(text::NO_SCHEDULE_LOG.get(language))]
            } else {
                log.iter().map(|line| Line::from(line.as_str())).collect()
            };
            let paragraph = Paragraph::new(lines)
                .block(self.pane_block(text::SCHEDULE_LOG.get(language), true))
                .wrap(Wrap { trim: false });
            let bottom = paragraph
                .line_count(details.width.saturating_sub(2))
                .saturating_sub(usize::from(details.height));
            frame.render_widget(paragraph.scroll((bottom as u16, 0)), details);
        } else if let Some(row) = selected {
            let (rule, last, next, cwds) = Self::schedule_values(row);
            let lines = [
                Line::from(format!(
                    "[{}] {} · {}",
                    schedule_source(&row.key, language),
                    row.name,
                    self.schedule_status(row)
                ))
                .bold(),
                Line::from(format!("{}  {rule}", text::SCHEDULE_RULE.get(language))),
                Line::from(format!("{}  {last}", text::SCHEDULE_LAST_RUN.get(language))),
                Line::from(format!("{}  {next}", text::SCHEDULE_NEXT_RUN.get(language))),
                Line::from(format!("{}  {cwds}", text::SCHEDULE_CWD.get(language))),
            ];
            frame.render_widget(
                Paragraph::new(lines.to_vec())
                    .block(self.pane_block(text::SCHEDULE_DETAILS.get(language), true))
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
        lines.extend(key_hints(hint.get(language), &self.keys, language));
        lines.extend(key_hints(
            text::SCHEDULE_FOOTER.get(language),
            &self.keys,
            language,
        ));
        frame.render_widget(Paragraph::new(lines), footer);

        if let Some(menu) = &self.menu {
            self.render_menu(frame, body, menu);
        }
        if let Some(scroll) = self.help_scroll {
            self.page_height = usize::from(area.height.saturating_sub(2));
            self.help_scroll = Some(self.render_help(frame, area, scroll));
        }
    }

    fn schedule_status(&self, row: &Schedule) -> String {
        let status = match row.enabled {
            _ if row.running => text::SCHEDULE_RUNNING,
            Some(true) => text::SCHEDULE_ENABLED,
            Some(false) => text::SCHEDULE_PAUSED,
            None => text::SCHEDULE_UNKNOWN,
        }
        .get(self.language);
        match row.last_succeeded {
            Some(true) => format!("{status} ✓"),
            Some(false) => format!("{status} ✗ {}", text::SCHEDULE_FAILED.get(self.language)),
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
            if row.cwds.is_empty() {
                "—".into()
            } else {
                row.cwds.join(", ")
            },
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
        let reason = match row {
            Some(Row::Conversation { entry }) => self.description_reason(&entry.conversation.key()),
            _ => None,
        };
        let hit = match row {
            Some(Row::Conversation { entry }) => self.matched_snippet(entry),
            _ => None,
        };
        let text = match (reason, hit, row) {
            (Some(reason), _, _) => vec![
                Line::from(text::DESCRIPTION_REASON.get(self.language)).bold(),
                Line::from(reason),
            ],
            (None, Some(hit), _) => vec![
                Line::from(text::SEARCH_MATCH.get(self.language)).bold(),
                Line::from(hit),
            ],
            (None, None, Some(Row::Conversation { entry }))
                if !entry.conversation.preview.is_empty() =>
            {
                let mut lines = Vec::new();
                for message in &entry.conversation.preview {
                    let role = match message.role {
                        Role::User => text::YOU.get(self.language),
                        Role::Assistant => agent_name(entry.conversation.agent, self.language),
                    };
                    lines.push(Line::from(role).bold());
                    lines.extend(message.text.lines().map(Line::from));
                    lines.push(Line::default());
                }
                lines.pop();
                lines
            }
            (None, None, Some(Row::Conversation { .. })) => {
                vec![Line::from(text::NO_PREVIEW.get(self.language))]
            }
            _ => vec![Line::from(text::SELECT_CONVERSATION.get(self.language))],
        };
        let paragraph = Paragraph::new(text)
            .block(self.pane_block(text::PREVIEW.get(self.language), true))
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
                    text::SUBAGENT.get(self.language)
                } else {
                    agent_name(entry.conversation.agent, self.language)
                },
                row_title(entry, self.language)
                    .lines()
                    .next()
                    .unwrap_or_default(),
            ),
            Row::Shell { terminal, .. } => format!(
                "  ● [{}] {}",
                text::SHELL.get(self.language),
                terminal.shell_label(),
            ),
            Row::More {
                count, expanded, ..
            } => {
                if *expanded {
                    text::COLLAPSE.get(self.language).into()
                } else {
                    text::more(count).get(self.language)
                }
            }
        }
    }

    fn render_browser(
        frame: &mut Frame<'_>,
        area: Rect,
        browser: &mut FolderBrowser,
        language: crate::i18n::Language,
        home: &Path,
        keymap: &Keymap,
    ) {
        let search_height = u16::from(browser.search_prompt.is_some());
        let keys = if browser.search_prompt.is_some() {
            text::BROWSER_SEARCH_KEYS
        } else {
            text::BROWSER_HINT
        };
        let hints = Paragraph::new(key_hints(keys.get(language), keymap, language))
            .wrap(Wrap { trim: true });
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
        frame.render_widget(
            Line::from(text::ADD_FOLDER.get(language).trim()).bold(),
            header,
        );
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
            frame.render_widget(Line::from(message.get(language)).yellow(), list_area);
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
                    text::CONNECT_OPTION.get(self.language)
                } else {
                    text::RESUME_OPTION.get(self.language)
                };
                (
                    text::CONVERSATION_MENU.get(self.language),
                    title.lines().next().unwrap_or_default().to_owned(),
                    vec![
                        Line::from(label),
                        Line::from(text::RENAME_OPTION.get(self.language)),
                        Line::from(text::TRASH_OPTION.get(self.language)),
                        Line::from(text::PREVIEW_OPTION.get(self.language)),
                        Line::from(text::CONVERSATION_MANAGE_OPTION.get(self.language)),
                    ],
                )
            }
            Menu::Shell(terminal) => (
                text::SHELL_MENU.get(self.language),
                terminal.name.clone(),
                vec![
                    Line::from(text::FOCUS_SHELL_OPTION.get(self.language)),
                    Line::from(text::CLOSE_SHELL_OPTION.get(self.language)),
                ],
            ),
            Menu::ConfirmCloseShell(terminal) => (
                text::CONFIRM_CLOSE_SHELL.get(self.language),
                terminal.name.clone(),
                vec![
                    Line::from(text::CLOSE_SHELL_WARNING.get(self.language)).fg(Color::Yellow),
                    Line::from(text::CONFIRM_OPTION.get(self.language)),
                ],
            ),
            Menu::Folder(folder) => (
                text::FOLDER_MENU.get(self.language),
                Self::folder_name(folder, &self.home),
                vec![
                    Line::from(text::NEW_OPTION.get(self.language)),
                    Line::from(if self.catalog.pinned(folder) {
                        text::UNPIN_OPTION.get(self.language)
                    } else {
                        text::PIN_OPTION.get(self.language)
                    }),
                    Line::from(text::HIDE_OPTION.get(self.language)),
                    Line::from(text::FOLDER_MANAGE_OPTION.get(self.language)),
                ],
            ),
            Menu::Schedule(key, name, enabled) => {
                let toggle = enabled.map(|enabled| {
                    Line::from(
                        if enabled {
                            text::SCHEDULE_PAUSE_OPTION
                        } else {
                            text::SCHEDULE_ENABLE_OPTION
                        }
                        .get(self.language),
                    )
                });
                (
                    text::SCHEDULE_ACTIONS.get(self.language),
                    format!(
                        "[{}] {}",
                        schedule_source(key, self.language),
                        name.lines().next().unwrap_or_default()
                    ),
                    toggle
                        .into_iter()
                        .chain(
                            if key.agent().is_none() {
                                text::SYSTEM_SCHEDULE_OPTIONS
                            } else {
                                text::SCHEDULE_DELETE_OPTION
                            }
                            .get(self.language)
                            .lines()
                            .map(Line::from),
                        )
                        .collect(),
                )
            }
            Menu::ConfirmScheduleDelete(key, name) => (
                text::CONFIRM_SCHEDULE_DELETE.get(self.language),
                format!(
                    "[{}] {}",
                    schedule_source(key, self.language),
                    name.lines().next().unwrap_or_default()
                ),
                vec![Line::from(text::CONFIRM_OPTION.get(self.language))],
            ),
            Menu::Trashed(_, title, _) => (
                text::TRASH_MENU.get(self.language),
                title.lines().next().unwrap_or_default().to_owned(),
                vec![
                    Line::from(text::RESTORE_OPTION.get(self.language)),
                    Line::from(text::PURGE_OPTION.get(self.language)),
                ],
            ),
            Menu::ConfirmDelete(_, title, running, kind) => {
                let (heading, warning) = match kind {
                    DeleteKind::Trash => (
                        text::CONFIRM_TRASH.get(self.language),
                        text::TRASH_WARNING.get(self.language),
                    ),
                    DeleteKind::Permanent => (
                        text::CONFIRM_PURGE.get(self.language),
                        text::PURGE_WARNING.get(self.language),
                    ),
                };
                let mut lines = vec![Line::from(warning)];
                if *running {
                    lines
                        .push(Line::from(text::CLOSE_WARNING.get(self.language)).fg(Color::Yellow));
                }
                lines.push(Line::from(text::CONFIRM_OPTION.get(self.language)));
                (
                    heading,
                    title.lines().next().unwrap_or_default().to_owned(),
                    lines,
                )
            }
            Menu::Manage => (
                text::MANAGE_MENU.get(self.language),
                String::new(),
                vec![
                    Line::from(text::ADD_FOLDER_OPTION.get(self.language)),
                    Line::from(text::HIDDEN_FOLDERS_OPTION.get(self.language)),
                    Line::from(text::OPEN_TRASH_OPTION.get(self.language)),
                    Line::from(text::KEYS_OPTION.get(self.language)),
                    Line::from(text::CLOSE_IDLE_OPTION.get(self.language)),
                    Line::from(
                        if self.keep_awake {
                            text::KEEP_AWAKE_ON
                        } else {
                            text::KEEP_AWAKE_OFF
                        }
                        .get(self.language),
                    ),
                ],
            ),
            Menu::ConfirmCloseIdle(idle) => (
                text::CONFIRM_CLOSE_IDLE.get(self.language),
                text::close_idle_count(idle.len()).get(self.language),
                text::CLOSE_IDLE_NOTE
                    .get(self.language)
                    .lines()
                    .map(Line::from)
                    .collect(),
            ),
            Menu::Key(shortcut) => (
                text::KEY_MENU_TITLE.get(self.language),
                shortcut.description(self.language).into(),
                text::KEY_OPTIONS
                    .get(self.language)
                    .lines()
                    .map(Line::from)
                    .collect(),
            ),
            Menu::KeyConflict(conflict) => {
                let (message, lines) = self.conflict_lines(conflict);
                (text::KEY_CONFLICT.get(self.language), message, lines)
            }
            Menu::ResetKeys => (
                text::RESET_KEYS.get(self.language),
                text::RESET_KEYS_NOTE.get(self.language).into(),
                vec![Line::from(text::RESET_KEYS_CONFIRM.get(self.language))],
            ),
            Menu::ConfirmUsageReset(agent) => {
                let (title, lines) = self.usage_reset_confirmation(*agent);
                (title, String::new(), lines)
            }
            Menu::Input(InputKind::AddFolder, input) => (
                text::ADD_FOLDER.get(self.language),
                input.display(width.saturating_sub(2)),
                vec![Line::from(text::ADD_FOLDER_HINT.get(self.language))],
            ),
            Menu::Input(InputKind::ScheduleTime(_), input) => (
                text::SCHEDULE_TIME.get(self.language),
                input.display(width.saturating_sub(2)),
                vec![Line::from(text::SCHEDULE_TIME_NOTE.get(self.language))],
            ),
            Menu::Input(InputKind::Rename(_), input) => (
                text::RENAME.get(self.language),
                input.display(width.saturating_sub(2)),
                vec![Line::from(text::RENAME_HINT.get(self.language))],
            ),
            Menu::New(folder) => (
                text::NEW_CONVERSATION.get(self.language),
                Self::folder_name(folder, &self.home),
                Program::ALL
                    .iter()
                    .enumerate()
                    .map(|(i, program)| {
                        Line::from(format!("{}  {}", i + 1, program.label(self.language)))
                    })
                    .collect(),
            ),
        };
        if !context.is_empty() {
            lines.insert(0, Line::from(context).bold());
        }
        if !matches!(menu, Menu::Input(..)) {
            lines.push(Line::from(text::CANCEL_OPTION.get(self.language)));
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

fn schedule_source(key: &ScheduleKey, language: crate::i18n::Language) -> &'static str {
    match key.agent() {
        Some(agent) => agent_name(agent, language),
        None => text::SYSTEM.get(language),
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
#[cfg(unix)]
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

#[cfg(not(unix))]
fn local_offset(_secs: i64) -> chrono::FixedOffset {
    chrono::FixedOffset::east_opt(0).expect("zero offset is valid")
}

#[cfg(all(test, unix))]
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
