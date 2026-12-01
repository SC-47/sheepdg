use crate::{ensure, error::Result};
use crossterm::event::{KeyEvent, MouseEvent};
use ratatui::{
    layout::{Position, Rect},
    style::{Color, Modifier, Style},
    widgets::{Block, Paragraph},
    Frame,
};

use super::{input, shell_target, App, Focus, Row, View};
use crate::i18n::{text, Language};
use crate::{
    stream::{Grid, StreamSource, TerminalStream, Update},
    OpenedTerminal,
};

pub(super) struct LivePane {
    address: String,
    name: String,
    observe: bool,
    size: Grid,
    stream: Option<Box<dyn TerminalStream>>,
    parser: vt100::Parser,
    keyboard: input::Keyboard,
    // The attach paint establishes the program's keyboard and paste modes.
    waiting: Option<Vec<PaneInput>>,
    error: Option<crate::error::Error>,
}

enum PaneInput {
    Key(KeyEvent),
    Paste(String),
    Mouse(MouseEvent, u16, u16),
}

impl App {
    pub(super) fn selected_terminal(&self) -> Option<OpenedTerminal> {
        if self.focus == Focus::Preview || !matches!(self.view, View::Conversations) {
            return None;
        }
        if let Some(opened) = &self.opened {
            return Some(opened.clone());
        }
        let entry = match self.selected()? {
            Row::Shell { terminal, .. } => return Some(shell_target(terminal)),
            Row::Conversation { entry } => entry,
            _ => return None,
        };
        let terminal = entry.terminal?;
        if self.focus == Focus::List
            && (self.description_reason(&entry.conversation.key()).is_some()
                || self.matched_snippet(&entry).is_some())
        {
            return None;
        }
        Some(OpenedTerminal {
            address: terminal.address.clone(),
            name: terminal
                .name
                .clone()
                .unwrap_or_else(|| terminal.address.clone()),
        })
    }

    pub fn open_terminal(&mut self, opened: OpenedTerminal, new_session: bool) {
        // A new or incognito session can have no catalog row. Keep its
        // viewer associated with the launch folder until selection changes.
        if new_session {
            let folder = self.selected().map(|row| row.folder().to_owned());
            if let Some(index) = self.rows().iter().position(|row| {
                matches!(row,
                Row::Folder(path) if Some(*path) == folder.as_deref())
            }) {
                self.selected = index;
            }
        }
        self.focus_terminal(opened);
    }

    pub(super) fn focus_terminal(&mut self, opened: OpenedTerminal) {
        let rows = self.rows();
        let target = rows
            .iter()
            .enumerate()
            .find(|(_, row)| row.address() == Some(&opened.address));
        let is_shell = matches!(target, Some((_, Row::Shell { .. })));
        if let Some((index, _)) = target {
            self.selected = index;
        }
        self.opened = (!is_shell).then_some(opened);
        self.focus = Focus::Terminal;
    }

    pub fn sync_stream(&mut self, source: &impl StreamSource, area: Rect) {
        let Some(target) = self.selected_terminal() else {
            self.live = None;
            return;
        };
        let right = self.panes(area).1;
        let size = Grid::new(
            right.width.saturating_sub(2),
            right.height.saturating_sub(2),
        );
        let observe = self.focus != Focus::Terminal;
        if let Some(live) = &mut self.live {
            if live.address == target.address && live.observe == observe {
                if !observe && live.size != size {
                    live.size = size;
                    live.parser.set_size(size.rows, size.cols);
                    if let Some(stream) = &live.stream {
                        stream.resize(size);
                    }
                }
                return;
            }
        }
        // Drop the old transport before asking hc for the replacement.
        self.live = None;
        let (stream, error) = match source.connect(&target.address, observe, size) {
            Ok(stream) => (Some(stream), None),
            Err(error) => (None, Some(error)),
        };
        self.live = Some(LivePane {
            address: target.address,
            name: target.name,
            observe,
            size,
            stream,
            parser: vt100::Parser::new(size.rows, size.cols, 0),
            keyboard: input::Keyboard::default(),
            waiting: Some(Vec::new()),
            error,
        });
    }

    pub fn streaming(&self) -> bool {
        self.live.as_ref().is_some_and(|live| live.stream.is_some())
    }

    /// Limit each batch so continuous terminal output cannot starve input.
    pub fn poll_stream(&mut self) -> (bool, Option<super::Action>) {
        let Some(live) = self.live.as_mut() else {
            return (false, None);
        };
        let mut changed = false;
        for _ in 0..32 {
            match live.poll() {
                Ok(Some(Update::Paint(bytes))) => {
                    live.parser.process(&bytes);
                    live.keyboard.process(&bytes);
                    if let Some(waiting) = live.waiting.take() {
                        for event in waiting {
                            live.send(event);
                        }
                    }
                }
                Ok(Some(Update::Resize(size))) => {
                    live.size = size;
                    live.parser.set_size(size.rows, size.cols);
                }
                Ok(Some(Update::End(reason))) => {
                    let reason = if reason == "closed" {
                        text::CLOSED.get(self.language)
                    } else {
                        &reason
                    };
                    self.status(text::terminal_ended(reason).get(self.language));
                    self.live = None;
                    self.opened = None;
                    self.focus = Focus::List;
                    return (true, Some(super::Action::Refresh));
                }
                Ok(None) => break,
                Err(error) => {
                    live.stream = None;
                    live.error = Some(error);
                    return (true, None);
                }
            }
            changed = true;
        }
        (changed, None)
    }
}

impl LivePane {
    pub(super) fn failed(&self) -> bool {
        self.stream.is_none()
    }
    fn poll(&self) -> Result<Option<Update>> {
        let Some(stream) = &self.stream else {
            return Ok(None);
        };
        let update = stream.poll()?;
        if let Some(Update::Resize(size)) = update {
            ensure!(
                u32::from(size.cols) * u32::from(size.rows) <= 4_000_000,
                text::GRID_TOO_LARGE.diagnostic()
            );
        }
        Ok(update)
    }

    fn send(&mut self, event: PaneInput) {
        let Some(stream) = &self.stream else {
            return;
        };
        if let Some(waiting) = &mut self.waiting {
            waiting.push(event);
            return;
        }
        let screen = self.parser.screen();
        let bytes = match event {
            PaneInput::Key(key) => self.keyboard.encode(key, screen),
            PaneInput::Paste(text) => input::paste(&text, screen),
            PaneInput::Mouse(mouse, x, y) => input::mouse(mouse, x, y, screen).unwrap_or_default(),
        };
        if !bytes.is_empty() {
            stream.input(bytes);
        }
    }

    pub(super) fn key(&mut self, key: KeyEvent) {
        self.send(PaneInput::Key(key));
    }

    pub(super) fn paste(&mut self, text: &str) {
        self.send(PaneInput::Paste(text.to_owned()));
    }

    pub(super) fn mouse(&mut self, event: MouseEvent, inner: Rect) {
        let pos = Position::new(event.column, event.row);
        if inner.contains(pos) {
            self.send(PaneInput::Mouse(
                event,
                pos.x - inner.x + 1,
                pos.y - inner.y + 1,
            ));
        }
    }

    pub(super) fn render(
        &self,
        frame: &mut Frame<'_>,
        area: Rect,
        block: Block,
        language: Language,
    ) {
        let inner = block.inner(area);
        let mode = if self.observe {
            text::OBSERVE
        } else {
            text::INPUT
        }
        .get(language);
        frame.render_widget(block.title(format!(" {mode} · {} ", self.name)), area);
        if let Some(error) = &self.error {
            let message = text::connect_failed(language.error(error.as_ref())).get(language);
            frame.render_widget(Paragraph::new(message).wrap(Default::default()), inner);
            return;
        }
        let screen = self.parser.screen();
        // Observers keep the remote grid. Show the cursor's region if it is
        // larger than the pane, without changing the program's wrapping.
        let (cy, cx) = screen.cursor_position();
        let top = cy.saturating_add(1).saturating_sub(inner.height);
        let left = cx.saturating_add(1).saturating_sub(inner.width);
        for y in 0..inner.height {
            for x in 0..inner.width {
                let Some(cell) = screen.cell(top + y, left + x) else {
                    continue;
                };
                if cell.is_wide_continuation() || (cell.is_wide() && x + 1 == inner.width) {
                    continue;
                }
                let mut modifiers = Modifier::empty();
                modifiers.set(Modifier::BOLD, cell.bold());
                modifiers.set(Modifier::ITALIC, cell.italic());
                modifiers.set(Modifier::UNDERLINED, cell.underline());
                modifiers.set(Modifier::REVERSED, cell.inverse());
                let style = Style::new()
                    .fg(color(cell.fgcolor()))
                    .bg(color(cell.bgcolor()))
                    .add_modifier(modifiers);
                let target = &mut frame.buffer_mut()[(inner.x + x, inner.y + y)];
                if cell.has_contents() {
                    target.set_symbol(&cell.contents());
                }
                target.set_style(style);
            }
        }
        if !self.observe && !screen.hide_cursor() && !inner.is_empty() {
            frame.set_cursor_position((
                inner.x + (cx - left).min(inner.width - 1),
                inner.y + (cy - top).min(inner.height - 1),
            ));
        }
    }
}

fn color(c: vt100::Color) -> Color {
    match c {
        vt100::Color::Default => Color::Reset,
        vt100::Color::Idx(i) => Color::Indexed(i),
        vt100::Color::Rgb(r, g, b) => Color::Rgb(r, g, b),
    }
}
