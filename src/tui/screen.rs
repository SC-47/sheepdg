use std::path::Path;

use ratatui::{
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, Clear, List, ListItem, ListState, Paragraph, Wrap},
    Frame,
};

use super::{agent_name, row_title, App, DeleteKind, Focus, InputKind, Menu, Program, Row, View};
use crate::Role;

/// Colors the key of each `key label` hint so a key such as `/` cannot be
/// read as a separator between labels.
fn key_hints(text: &str) -> Vec<Line<'_>> {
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
                match group.rsplit_once(' ') {
                    Some((k, label)) => {
                        spans.push(Span::styled(k, key));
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
    fn regions(&self, area: Rect) -> [Rect; 3] {
        Layout::vertical([
            Constraint::Length(2),
            Constraint::Min(0),
            Constraint::Length(2 + u16::from(self.status.is_some())),
        ])
        .areas(area)
    }

    pub fn panes(&self, area: Rect) -> (Rect, Rect) {
        let body = self.regions(area)[1];
        let width = ((u32::from(body.width) * u32::from(self.list_percent) + 50) / 100) as u16;
        (
            Rect::new(body.x, body.y, width, body.height),
            Rect::new(body.x + width, body.y, body.width - width, body.height),
        )
    }

    fn pane_block(&self, title: &'static str, right: bool) -> Block<'static> {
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
        let [header, _, footer] = self.regions(area);
        let (list, preview) = self.panes(area);
        let scope = if self.catalog.interactive_only() {
            "僅互動"
        } else {
            "全部"
        };
        let search = if self.full_text {
            "全文"
        } else {
            "標題／資料夾"
        };
        let query = if self.editing || !self.query.is_empty() {
            format!(
                "搜尋（{search}） › {}{}",
                self.query,
                if self.editing { "▏" } else { "" }
            )
        } else {
            format!("搜尋範圍　{search}")
        };
        frame.render_widget(
            Paragraph::new(vec![
                Line::from(format!("sheepdg  ·  {scope}")).bold(),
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
                " 資料夾與對話 ",
                items,
                if self.query.trim().is_empty() {
                    "尚無對話"
                } else {
                    "找不到符合的對話"
                },
            );
            if let Some(live) = &self.live {
                live.render(frame, preview, self.pane_block("", true));
            } else if !preview.is_empty() {
                self.preview_back = self.render_preview(frame, preview, rows.get(self.selected));
            }
        } else {
            self.render_view(frame, list, list_state);
            self.render_preview(frame, preview, None);
        }

        let keys = if self.focus == Focus::Terminal {
            "輸入會傳送到終端機"
        } else if self.focus == Focus::Preview {
            "↑↓ 捲動　Esc 返回"
        } else if self.editing {
            "Enter 確定　Esc 清除"
        } else if matches!(self.menu, Some(Menu::Input(..))) {
            "Enter 儲存　Esc 取消"
        } else if self.menu.is_some() {
            "數字 選擇　0／Esc 取消"
        } else if !matches!(self.view, View::Conversations) {
            "↑↓ 移動　Enter 選擇　r 更新　Esc 返回"
        } else if area.width >= 75 {
            "↑↓ 移動  Enter 開啟  空白 選單  n 新建  / 搜尋  f 範圍  a 篩選  r 更新"
        } else {
            "Enter 開啟　空白 選單　/ 搜尋　m 管理"
        };
        let mut lines = Vec::new();
        if let Some(message) = &self.status {
            lines.push(Line::from(message.lines().next().unwrap_or_default()).yellow());
        }
        lines.extend(key_hints(keys));
        lines.extend(key_hints(if self.focus == Focus::Terminal {
            "F12 回清單"
        } else {
            "F12 回清單  < > 調欄寬  p 預覽  m 管理  q 離開"
        }));
        frame.render_widget(Paragraph::new(lines), footer);

        if let Some(menu) = &self.menu {
            self.render_menu(frame, list, menu);
        }
    }

    fn render_view(&self, frame: &mut Frame<'_>, body: Rect, state: &mut ListState) {
        let (title, empty, items): (_, _, Vec<_>) = match self.view {
            View::HiddenFolders => (
                " 隱藏資料夾 ",
                "沒有隱藏的資料夾",
                self.catalog
                    .hidden_folders()
                    .map(|folder| ListItem::new(self.folder_name(folder)))
                    .collect(),
            ),
            View::Trash => (
                " 垃圾桶 · 刪除日期 ",
                "垃圾桶是空的",
                self.catalog
                    .trash()
                    .into_iter()
                    .map(|row| {
                        let date = chrono::DateTime::from_timestamp_millis(row.deleted_at)
                            .map_or_else(
                                || "日期不明".to_owned(),
                                |at| {
                                    at.with_timezone(&chrono::Local)
                                        .format("%Y-%m-%d")
                                        .to_string()
                                },
                            );
                        ListItem::new(format!(
                            "{date} [{}] {}",
                            agent_name(row.key.agent),
                            row.title
                                .unwrap_or(&row.key.id)
                                .lines()
                                .next()
                                .unwrap_or_default()
                        ))
                    })
                    .collect(),
            ),
            View::Conversations => return,
        };
        state.select((!items.is_empty()).then_some(self.view_selected));
        self.render_list(frame, body, state, title, items, empty);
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
        let text = match row {
            Some(Row::Conversation { entry }) if !entry.conversation.preview.is_empty() => {
                let mut lines = Vec::new();
                for message in &entry.conversation.preview {
                    let role = match message.role {
                        Role::User => "你",
                        Role::Assistant => agent_name(entry.conversation.agent),
                    };
                    lines.push(Line::from(role).bold());
                    lines.extend(message.text.lines().map(Line::from));
                    lines.push(Line::default());
                }
                lines.pop();
                lines
            }
            Some(Row::Conversation { .. }) => vec![Line::from("沒有可預覽的訊息")],
            _ => vec![Line::from("選取對話查看最近訊息")],
        };
        let paragraph = Paragraph::new(text)
            .block(self.pane_block(" 預覽 ", true))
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

    fn folder_name(&self, folder: &Path) -> String {
        match folder.strip_prefix(&self.home) {
            Ok(relative) if relative.as_os_str().is_empty() => "~".into(),
            Ok(relative) => format!("~/{}", relative.display()),
            Err(_) => folder.display().to_string(),
        }
    }

    fn row_label(&self, row: &Row<'_>) -> String {
        match row {
            Row::Folder(folder) => {
                let name = self.folder_name(folder);
                if self.catalog.pinned(folder) {
                    format!("{name} ◆")
                } else {
                    name
                }
            }
            Row::Conversation { entry } => format!(
                "  {}[{}] {}",
                if entry.running() { "● " } else { "" },
                agent_name(entry.conversation.agent),
                row_title(entry).lines().next().unwrap_or_default(),
            ),
            Row::More {
                count, expanded, ..
            } => {
                if *expanded {
                    "  收起".into()
                } else {
                    format!("  更多…（{count}）")
                }
            }
        }
    }

    fn render_menu(&self, frame: &mut Frame<'_>, area: Rect, menu: &Menu) {
        let width = 46.min(area.width);
        let (title, context, mut lines) = match menu {
            Menu::Conversation(_, title, running) => {
                let label = if *running {
                    "1  連接執行中的對話"
                } else {
                    "1  繼續對話"
                };
                (
                    " 對話操作 ",
                    title.lines().next().unwrap_or_default().to_owned(),
                    vec![
                        Line::from(label),
                        Line::from("2  改名"),
                        Line::from("3  移至垃圾桶"),
                        Line::from("4  預覽"),
                        Line::from("5  管理"),
                    ],
                )
            }
            Menu::Folder(folder) => (
                " 資料夾操作 ",
                self.folder_name(folder),
                vec![
                    Line::from("1  開新對話"),
                    Line::from(if self.catalog.pinned(folder) {
                        "2  取消釘選"
                    } else {
                        "2  釘選"
                    }),
                    Line::from("3  隱藏"),
                    Line::from("4  管理"),
                ],
            ),
            Menu::Trashed(_, title, _) => (
                " 垃圾桶操作 ",
                title.lines().next().unwrap_or_default().to_owned(),
                vec![Line::from("1  還原"), Line::from("2  永久刪除…")],
            ),
            Menu::ConfirmDelete(_, title, running, kind) => {
                let (heading, warning) = match kind {
                    DeleteKind::Trash => (" 確認移至垃圾桶 ", "可從垃圾桶還原對話"),
                    DeleteKind::Permanent => (" 確認永久刪除 ", "將刪除對話紀錄，無法還原"),
                };
                let mut lines = vec![Line::from(warning)];
                if *running {
                    lines.push(Line::from("確認後會先關閉終端機").fg(Color::Yellow));
                }
                lines.push(Line::from("1  確認"));
                (
                    heading,
                    title.lines().next().unwrap_or_default().to_owned(),
                    lines,
                )
            }
            Menu::Manage => (
                " 管理 ",
                String::new(),
                vec![
                    Line::from("1  新增資料夾"),
                    Line::from("2  隱藏資料夾"),
                    Line::from("3  垃圾桶"),
                ],
            ),
            Menu::Input(InputKind::AddFolder, input) => (
                " 新增資料夾 ",
                input.display(width.saturating_sub(2)),
                vec![Line::from("輸入現有資料夾的路徑")],
            ),
            Menu::Input(InputKind::Rename(_), input) => (
                " 改名 ",
                input.display(width.saturating_sub(2)),
                vec![Line::from("清空可恢復原本的標題")],
            ),
            Menu::New(folder) => (
                " 開新對話 ",
                self.folder_name(folder),
                Program::ALL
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
            lines.push(Line::from("0  取消"));
        }
        let height = lines.len();
        let paragraph = Paragraph::new(lines);
        let height = (height as u16 + 2).min(area.height);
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
