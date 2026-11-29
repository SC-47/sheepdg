use std::path::Path;

use ratatui::{
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, Clear, List, ListItem, ListState, Paragraph, Wrap},
    Frame,
};

use super::{agent_name, row_title, App, DeleteKind, InputKind, Menu, Mode, Program, Row, View};
use crate::Role;

const WIDE_LIST_KEYS: &str = concat!(
    "↑↓ 移動  Enter 選單  o 開啟  n 新建  / 搜尋  f 範圍  a 篩選  r 更新  q 離開\n",
    "p 預覽  m 管理  [ ] 捲動",
);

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
    pub(super) fn render(&mut self, frame: &mut Frame<'_>, list_state: &mut ListState) {
        let area = frame.area();
        let narrow = area.width < 68;
        let list_help = matches!(self.view, View::Conversations)
            && !self.preview_open
            && !self.editing
            && self.menu.is_none();
        let compact_help = narrow
            || (list_help
                && WIDE_LIST_KEYS
                    .lines()
                    .any(|line| Line::from(line).width() > usize::from(area.width)));
        let footer_height = if area.width < 34 {
            4
        } else if compact_help {
            3
        } else {
            2
        };
        let [header, body, footer] = Layout::vertical([
            Constraint::Length(2),
            Constraint::Min(0),
            Constraint::Length(footer_height),
        ])
        .areas(area);
        if !matches!(self.view, View::Conversations) {
            self.render_view(frame, area, body, footer, list_state);
            return;
        }
        let [list, preview] = if self.preview_open {
            [Rect::default(), body]
        } else if narrow {
            [body, Rect::default()]
        } else {
            Layout::horizontal([Constraint::Percentage(48), Constraint::Percentage(52)]).areas(body)
        };

        let mode = if self.mode == Mode::Phone {
            "手機"
        } else {
            "電腦"
        };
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
                Line::from(format!("sheepdg  ·  {mode}  ·  {scope}")).bold(),
                Line::from(query).style(if self.editing {
                    Style::new().fg(Color::Yellow)
                } else {
                    Style::default()
                }),
            ]),
            header,
        );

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
        if !preview.is_empty() {
            self.preview_back = self.render_preview(frame, preview, rows.get(self.selected));
        }

        let keys = if self.preview_open {
            "↑↓ 捲動　0／Esc 返回"
        } else if self.editing {
            "Enter 確定　Esc 清除"
        } else if matches!(self.menu, Some(Menu::Input(..))) {
            "Enter 儲存　Esc 取消"
        } else if matches!(self.menu, Some(Menu::DetachHint(_))) {
            ""
        } else if self.menu.is_some() {
            "數字 選擇　0／Esc 取消　q 離開"
        } else if compact_help {
            "↑↓ 移動　Enter 選單　/ 搜尋\nf 範圍　a 篩選　r 更新　q 離開\np 預覽　m 管理"
        } else {
            WIDE_LIST_KEYS
        };
        let (status, help) = if let Some(message) = &self.status {
            let [status, help] =
                Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).areas(footer);
            frame.render_widget(
                Paragraph::new(message.as_str())
                    .wrap(Wrap { trim: true })
                    .fg(Color::Yellow),
                status,
            );
            (true, help)
        } else {
            (false, footer)
        };
        let keys = if status && compact_help {
            "Enter 選單　/ 搜尋　q 離開"
        } else {
            keys
        };
        frame.render_widget(
            Paragraph::new(key_hints(keys)).wrap(Wrap { trim: true }),
            help,
        );

        if let Some(menu) = &self.menu {
            self.render_menu(frame, area, menu);
        }
    }

    fn render_view(
        &self,
        frame: &mut Frame<'_>,
        area: Rect,
        body: Rect,
        footer: Rect,
        state: &mut ListState,
    ) {
        let (title, empty, action, items): (_, _, _, Vec<_>) = match self.view {
            View::HiddenFolders => (
                " 隱藏資料夾 ",
                "沒有隱藏的資料夾",
                "取消隱藏",
                self.catalog
                    .hidden_folders()
                    .map(|folder| ListItem::new(self.folder_name(folder)))
                    .collect(),
            ),
            View::Trash => (
                " 垃圾桶 · 刪除日期 ",
                "垃圾桶是空的",
                "選單",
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
        let message = self.status.as_deref().unwrap_or("0／Esc 返回");
        frame.render_widget(
            Paragraph::new(format!("↑↓ 移動　Enter {action}\n{message}")).wrap(Wrap { trim: true }),
            footer,
        );
        if let Some(menu) = &self.menu {
            self.render_menu(frame, area, menu);
        }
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
        let block = Block::bordered().title(title);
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
            .block(Block::bordered().title(" 預覽 "))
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
        let width = 46.min(area.width.saturating_sub(4));
        let (title, context, mut lines) = match menu {
            Menu::Conversation(_, title, running) => {
                let label = match (running, self.mode) {
                    (true, Mode::Desktop) => "1  連接執行中的對話",
                    (true, Mode::Phone) => "1  開啟執行中的對話",
                    (false, _) => "1  繼續對話",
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
            Menu::DetachHint(_) => {
                let mut lines = vec![Line::from(r"按 Ctrl+\ 可離開對話並回到 sheepdg。")];
                lines.extend(key_hints("Enter 繼續　d 不再提示　Esc 取消"));
                ("", String::new(), lines)
            }
        };
        if !context.is_empty() {
            lines.insert(0, Line::from(context).bold());
        }
        if !matches!(menu, Menu::Input(..) | Menu::DetachHint(_)) {
            lines.push(Line::from("0  取消"));
        }
        let mut height = lines.len();
        let mut paragraph = Paragraph::new(lines);
        if matches!(menu, Menu::DetachHint(_)) {
            paragraph = paragraph.wrap(Wrap { trim: true });
            height = paragraph.line_count(width.saturating_sub(2));
        }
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
