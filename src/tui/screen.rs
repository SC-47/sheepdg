use std::path::Path;

use ratatui::{
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, List, ListItem, ListState, Paragraph, Wrap},
    Frame,
};

use super::{browser::FolderBrowser, keys::Keymap};
use super::{row_title, App, Focus, Row};
use crate::i18n::text;
use crate::{transcript::PreviewEntry, Role};

fn tool_line(summary: &str, width: u16) -> Line<'_> {
    let line = Line::from(summary);
    let limit = usize::from(width);
    if line.width() <= limit || limit == 0 {
        return line.cyan();
    }
    let mut width = 0;
    let end = summary
        .char_indices()
        .find_map(|(index, ch)| {
            let mut utf8 = [0; 4];
            width += Line::from(&*ch.encode_utf8(&mut utf8)).width();
            (width >= limit).then_some(index)
        })
        .unwrap_or(summary.len());
    Line::from(vec![Span::raw(&summary[..end]), Span::raw("…")]).cyan()
}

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

    pub fn draw(&mut self, frame: &mut Frame<'_>) {
        let area = frame.area();
        if let Some(mut browser) = self.browser.take() {
            self.draw_browser(frame, area, &mut browser);
            self.browser = Some(browser);
            return;
        }
        let [header, body, footer] = self.regions(area);
        frame.render_widget(Line::from("sheepdg").bold(), header);
        let menu_area = match self.page {
            Some(page) => {
                page.draw(self, frame, body);
                body
            }
            None => {
                let query = Rect::new(header.x, header.y + 1, header.width, 1);
                self.draw_query(frame, query.intersection(header));
                self.draw_conversations(frame, body);
                self.split_panes(body).0
            }
        };
        self.draw_footer(frame, footer);
        if let Some(menu) = &self.menu {
            menu.draw(frame, menu_area);
        }
    }

    fn draw_query(&self, frame: &mut Frame<'_>, area: Rect) {
        let label = text::KEY_SEARCH.get();
        let query = &self.query;
        let line = if self.editing {
            Line::from(format!("{label} › {query}▏")).yellow()
        } else if query.is_empty() {
            Line::from(label)
        } else {
            Line::from(format!("{label} › {query}"))
        };
        frame.render_widget(line, area);
    }

    fn draw_conversations(&mut self, frame: &mut Frame<'_>, body: Rect) {
        self.load_preview();
        let (list, preview) = self.split_panes(body);
        self.page_height = usize::from(body.height.saturating_sub(2));
        let mut state = std::mem::take(&mut self.list);
        let rows = self.rows();
        state.select((!rows.is_empty()).then_some(self.selected));
        let items = rows
            .iter()
            .map(|row| ListItem::new(self.row_label(row)))
            .collect();
        let empty = if self.query.trim().is_empty() {
            text::NO_CONVERSATIONS
        } else {
            text::NO_MATCHES
        };
        let block = self.pane_block(text::CONVERSATIONS.get(), false);
        draw_list(frame, list, block, &mut state, items, empty.get());
        if let Some(live) = &self.live {
            let typing = self.focus == Focus::Terminal;
            live.render(frame, preview, self.pane_block("", true), typing);
        } else if !preview.is_empty() {
            let (back, limit) = self.render_preview(frame, preview, rows.get(self.selected));
            self.preview_back = back;
            self.preview_limit = limit;
        }
        self.list = state;
    }

    fn draw_footer(&self, frame: &mut Frame<'_>, area: Rect) {
        let hint = self.hint(area.width);
        let mut lines = Vec::new();
        if let Some(message) = &self.status {
            lines.push(Line::from(message.lines().next().unwrap_or_default()).yellow());
        }
        if self.focus == Focus::Terminal {
            lines.push(Line::from(text::TERMINAL_HINT.get()));
            lines.extend(key_hints(text::FOCUS_HINT.get(), &self.keys));
        } else {
            lines.extend(key_hints(&hint, &self.keys));
            let footer = if self.page.is_some() {
                text::PAGE_FOOTER_HINT
            } else if self.typing() {
                text::TEXT_FOOTER_HINT
            } else {
                text::FOOTER_HINT
            };
            lines.extend(key_hints(footer.get(), &self.keys));
        }
        let corner = Line::from(if self.page.is_none() {
            self.remaining_usage()
        } else {
            String::new()
        });
        let width = corner.width();
        let fits = lines
            .last()
            .is_some_and(|hint| hint.width() + 2 + width <= usize::from(area.width));
        let visible = lines.len() <= usize::from(area.height);
        frame.render_widget(Paragraph::new(lines), area);
        if width > 0 && fits && visible {
            let width = width as u16;
            frame.render_widget(
                corner,
                Rect::new(area.right() - width, area.bottom() - 1, width, 1),
            );
        }
    }

    /// What the keys do now.
    fn hint(&self, width: u16) -> String {
        if self.editing {
            return text::SEARCH_HINT.get().into();
        }
        if let Some(menu) = &self.menu {
            return if menu.is_input() {
                text::INPUT_HINT
            } else {
                text::MENU_HINT
            }
            .get()
            .into();
        }
        if let Some(page) = self.page {
            return page.hint(self).into();
        }
        let selected = self.selected();
        let tree = match selected {
            Some(Row::Group { .. }) => text::GROUP_TREE_HINT.get(),
            Some(Row::Conversation { entry, .. }) if entry.child_count > 0 => text::TREE_HINT.get(),
            _ => "",
        };
        let long = format!("{tree}{}", text::LIST_HINT.get());
        let fits = |hint: &str| {
            key_hints(hint, &self.keys)
                .first()
                .is_some_and(|line| line.width() <= usize::from(width))
        };
        if width >= 75 && fits(&long) {
            return long;
        }
        let narrow = format!("{tree}{}", text::NARROW_LIST_HINT.get());
        if fits(&narrow) {
            narrow
        } else {
            narrow.replace(text::NARROW_USAGE_KEY_HINT.get(), "")
        }
    }

    fn render_preview(
        &self,
        frame: &mut Frame<'_>,
        area: Rect,
        row: Option<&Row<'_>>,
    ) -> (usize, usize) {
        let mut block = self.pane_block(text::PREVIEW.get(), true);
        let mut lines = Vec::new();
        let mut task = None;
        match (row, &self.preview) {
            (Some(Row::Conversation { entry, .. }), Some((_, _, page))) => {
                let detailed = entry.conversation.step_preview();
                let marker = if page.older.is_some() {
                    text::PREVIEW_EARLIER
                } else {
                    text::PREVIEW_START
                };
                if entry.conversation.transcript.is_some() {
                    let mut marker = Line::from(format!(" {} ", marker.get())).right_aligned();
                    let available = usize::from(area.width)
                        .saturating_sub(Line::from(text::PREVIEW.get()).width() + 2);
                    if marker.width() > available {
                        let short = if page.older.is_some() {
                            text::PREVIEW_EARLIER_SHORT
                        } else {
                            text::PREVIEW_START_SHORT
                        };
                        marker = Line::from(short.get()).right_aligned();
                    }
                    if marker.width() <= available {
                        block = block.title_top(marker);
                    }
                }
                if detailed {
                    task = page
                        .task
                        .as_deref()
                        .or(entry.conversation.first_message.as_deref())
                        .map(|task| (task, page.older.is_none()));
                }
                let width = block.inner(area).width;
                for item in &page.entries {
                    match item {
                        PreviewEntry::Tool(summary) => lines.push(tool_line(summary, width)),
                        PreviewEntry::Message(message) => {
                            if !detailed {
                                let role = match message.role {
                                    Role::User => text::YOU.get(),
                                    Role::Assistant => entry.conversation.agent.name(),
                                };
                                lines.push(Line::from(role).bold());
                            }
                            lines.extend(message.text.lines().map(Line::from));
                            if !detailed {
                                lines.push(Line::default());
                            }
                        }
                    }
                }
                if !detailed {
                    lines.pop();
                }
                if lines.is_empty() && task.is_none() {
                    lines.push(Line::from(text::NO_PREVIEW.get()));
                }
            }
            _ => lines.push(Line::from(text::SELECT_CONVERSATION.get())),
        }
        let mut inner = block.inner(area);
        frame.render_widget(block, area);
        if let Some((task, at_start)) = task {
            let label = Line::from(text::PREVIEW_TASK.get()).bold();
            let excerpt = task
                .char_indices()
                .nth(512)
                .map_or(task, |(end, _)| &task[..end]);
            let mut heading = vec![label.clone()];
            heading.extend(excerpt.lines().take(3).map(Line::from));
            let prompt = Paragraph::new(heading).wrap(Wrap { trim: false });
            let count = prompt.line_count(inner.width);
            let height = count.min(usize::from((inner.height / 2).min(4))) as u16;
            if height != 0 {
                frame.render_widget(prompt, Rect { height, ..inner });
                inner.y += height;
                inner.height -= height;
            }
            if at_start
                && (count > usize::from(height) || excerpt != task || task.lines().nth(3).is_some())
            {
                lines.splice(
                    ..0,
                    std::iter::once(label).chain(task.lines().map(Line::from)),
                );
            }
        }

        let paragraph = Paragraph::new(lines).wrap(Wrap { trim: false });
        let offset = paragraph
            .line_count(inner.width)
            .saturating_sub(usize::from(inner.height));
        let back = self.preview_back.min(offset);
        frame.render_widget(
            paragraph.scroll(((offset - back).min(usize::from(u16::MAX)) as u16, 0)),
            inner,
        );
        (back, offset)
    }

    pub(super) fn folder_name(&self, folder: &Path) -> String {
        match folder.strip_prefix(&self.home) {
            Ok(relative) if relative.as_os_str().is_empty() => "~".into(),
            Ok(relative) => format!("~/{}", relative.display()),
            Err(_) => folder.display().to_string(),
        }
    }

    fn row_label(&self, row: &Row<'_>) -> String {
        let indent = if row.group().is_some() { "  " } else { "" };
        match row {
            Row::Group { name, expanded } => {
                let marker = if *expanded { '▾' } else { '▸' };
                format!("{marker} {name}")
            }
            Row::Folder(folder, _) => {
                let mut name = self.folder_name(folder);
                name.insert_str(0, indent);
                if self.catalog.pinned(folder) {
                    name.push_str(" ◆");
                }
                name
            }
            Row::Conversation { entry, .. } => format!(
                "{indent}  {}{}{}[{}] {}",
                "  ".repeat(entry.depth),
                match (entry.child_count, entry.expanded) {
                    (0, _) => String::new(),
                    (count, true) => format!("▾{count} "),
                    (count, false) => format!("▸{count} "),
                },
                if entry.any_running() { "● " } else { "" },
                if entry.conversation.subagent && !entry.conversation.is_run() {
                    text::SUBAGENT.get()
                } else {
                    entry.conversation.agent.name()
                },
                row_title(entry).lines().next().unwrap_or_default(),
            ),
            Row::Shell { terminal, .. } => {
                let agent = terminal.agent().filter(|(_, incognito)| !incognito);
                let kind = agent.map_or(text::SHELL.get(), |(agent, _)| agent.name());
                format!("{indent}  ● [{kind}] {}", terminal.shell_label())
            }
            Row::More {
                count, expanded, ..
            } => {
                let label = if *expanded {
                    text::COLLAPSE.get().into()
                } else {
                    text::more(count).get()
                };
                if indent.is_empty() {
                    label
                } else {
                    format!("{indent}  {label}")
                }
            }
        }
    }

    fn draw_browser(&self, frame: &mut Frame<'_>, area: Rect, browser: &mut FolderBrowser) {
        let search_height = u16::from(browser.search_prompt.is_some());
        let keys = if browser.search_prompt.is_some() {
            text::BROWSER_SEARCH_KEYS
        } else {
            text::BROWSER_HINT
        };
        let hints = Paragraph::new(key_hints(keys.get(), &self.keys)).wrap(Wrap { trim: true });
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

        let path = self
            .folder_name(&browser.directory)
            .replace(char::is_control, "�");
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
}

pub(super) fn draw_list(
    frame: &mut Frame<'_>,
    area: Rect,
    block: Block<'_>,
    state: &mut ListState,
    items: Vec<ListItem<'_>>,
    empty: &str,
) {
    if items.is_empty() {
        frame.render_widget(Paragraph::new(empty).block(block), area);
        return;
    }
    let selected = Style::new()
        .fg(Color::Cyan)
        .add_modifier(Modifier::REVERSED);
    let list = List::new(items)
        .block(block)
        .highlight_symbol("› ")
        .highlight_spacing(ratatui::widgets::HighlightSpacing::Always)
        .highlight_style(selected);
    frame.render_stateful_widget(list, area, state);
}

/// A Unix time in milliseconds as local time.
pub(super) fn local_date(at_ms: i64, format: &str) -> Option<String> {
    let at = chrono::DateTime::from_timestamp_millis(at_ms)?;
    let at = at.with_timezone(&local_offset(at.timestamp()));
    Some(at.format(format).to_string())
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
