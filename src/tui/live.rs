use std::path::{Path, PathBuf};

use crossterm::event::{KeyEvent, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{
    layout::{Position, Rect},
    style::{Color, Modifier, Style},
    widgets::{Block, Paragraph},
    Frame,
};

use super::{input, links, shell_target, App, Focus, Row, View};
use crate::i18n::{text, Language};
use crate::{
    ensure,
    error::Result,
    stream::{Grid, StreamSource, TerminalStream, Update},
    Herdr, OpenedTerminal,
};

pub(super) struct LivePane {
    address: String,
    name: String,
    cwd: Option<PathBuf>,
    observe: bool,
    size: Grid,
    stream: Option<Box<dyn TerminalStream>>,
    parser: vt100::Parser,
    repaint: Option<AttachRepaint>,
    link_press: Option<LinkPress>,
    keyboard: input::Keyboard,
    // The attach paint establishes the program's keyboard and paste modes.
    waiting: Option<Vec<PaneInput>>,
    error: Option<crate::error::Error>,
}

struct AttachRepaint {
    previous: vt100::Parser,
    bytes_seen: usize,
    marker_len: usize,
}

impl AttachRepaint {
    fn boundary(&mut self, bytes: &[u8]) -> std::result::Result<Option<usize>, ()> {
        const PREFIX: &[u8] = b"\x18\x1b[!p";
        const MARKER: &[u8] = b"\x1b[?9001";
        // hc 0.1.22 appends its Win32 input mode after the screen paint.
        // The marker can straddle DATA frames or share a frame with live output.
        for (byte, expected) in bytes.iter().zip(PREFIX.iter().skip(self.bytes_seen)) {
            if byte != expected {
                return Err(());
            }
        }
        self.bytes_seen += bytes.len();
        for (index, &byte) in bytes.iter().enumerate() {
            if self.marker_len == MARKER.len() && matches!(byte, b'h' | b'l') {
                return Ok(Some(index + 1));
            }
            if MARKER.get(self.marker_len) == Some(&byte) {
                self.marker_len += 1;
            } else {
                self.marker_len = usize::from(byte == MARKER[0]);
            }
        }
        // hc caps queued paint at 4 MiB.
        if self.bytes_seen >= 4 << 20 {
            return Err(());
        }
        Ok(None)
    }
}

struct LinkPress {
    event: MouseEvent,
    inner: Rect,
    position: (u16, u16),
    target: String,
}

pub(super) enum LinkMouse {
    PassThrough,
    Pending,
    Open(String),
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
            cwd: Some(
                terminal
                    .current_dir()
                    .map(Path::to_owned)
                    .unwrap_or_else(|| entry.conversation.folder.clone()),
            ),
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
                live.cwd = target.cwd;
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
        // hc's attach repaint omits OSC 8. Keep the old parser for this terminal
        // until the repaint can restore links on matching cells.
        // Taking only the parser also drops the transport before reconnecting.
        let repaint = self
            .live
            .take()
            .filter(|live| live.address == target.address)
            .map(|live| AttachRepaint {
                previous: live.repaint.map_or(live.parser, |repaint| repaint.previous),
                bytes_seen: 0,
                marker_len: 0,
            });
        let (stream, error) = match source.connect(&target.address, observe, size) {
            Ok(stream) => (Some(stream), None),
            Err(error) => (None, Some(error)),
        };
        self.live = Some(LivePane {
            address: target.address,
            name: target.name,
            cwd: target.cwd,
            observe,
            size,
            stream,
            parser: vt100::Parser::new(size.rows, size.cols, 0),
            repaint,
            link_press: None,
            keyboard: input::Keyboard::default(),
            waiting: Some(Vec::new()),
            error,
        });
    }

    pub fn streaming(&self) -> bool {
        self.live.as_ref().is_some_and(|live| live.stream.is_some())
    }

    pub fn open_link(&self, herdr: &impl Herdr, target: &str) -> Result<()> {
        let Some(live) = &self.live else {
            return Ok(());
        };
        links::open(target, || {
            herdr
                .live_terminal(&live.address)
                .ok()
                .flatten()
                .and_then(|terminal| terminal.current_dir().map(Path::to_owned))
                .or_else(|| live.cwd.clone())
        })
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
                    live.paint(&bytes);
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
    fn paint(&mut self, bytes: &[u8]) {
        if let Some(mut repaint) = self.repaint.take() {
            match repaint.boundary(bytes) {
                Ok(Some(end)) => {
                    self.parser.process(&bytes[..end]);
                    self.parser.restore_hyperlinks(&repaint.previous);
                    self.parser.process(&bytes[end..]);
                    return;
                }
                Ok(None) => self.repaint = Some(repaint),
                Err(()) => {}
            }
        }
        self.parser.process(bytes);
    }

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

    fn link_at(&self, event: MouseEvent, inner: Rect) -> Option<((u16, u16), &str)> {
        let pos = Position::new(event.column, event.row);
        if self.failed() || !event.modifiers.is_empty() || !inner.contains(pos) {
            return None;
        }
        let screen = self.parser.screen();
        let (top, left) = viewport(screen, inner);
        let x = pos.x - inner.x;
        let position = (top + (pos.y - inner.y), left + x);
        let cell = screen.cell(position.0, position.1)?;
        if (cell.is_wide_continuation() && x == 0) || (cell.is_wide() && x + 1 == inner.width) {
            return None;
        }
        Some((position, cell.hyperlink()?))
    }

    pub(super) fn link_mouse(&mut self, event: MouseEvent, inner: Rect) -> LinkMouse {
        if let Some(press) = self.link_press.take() {
            if event.kind == MouseEventKind::Up(MouseButton::Left)
                && event.column == press.event.column
                && event.row == press.event.row
                && self.link_at(event, inner) == Some((press.position, press.target.as_str()))
            {
                return LinkMouse::Open(press.target);
            }
            if !self.observe {
                self.mouse(press.event, press.inner);
            }
        }
        if event.kind == MouseEventKind::Down(MouseButton::Left) {
            if let Some((position, target)) = self.link_at(event, inner) {
                self.link_press = Some(LinkPress {
                    event,
                    inner,
                    position,
                    target: target.to_owned(),
                });
                return LinkMouse::Pending;
            }
        }
        LinkMouse::PassThrough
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
        let (top, left) = viewport(screen, inner);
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

fn viewport(screen: &vt100::Screen, inner: Rect) -> (u16, u16) {
    let (cy, cx) = screen.cursor_position();
    (
        cy.saturating_add(1).saturating_sub(inner.height),
        cx.saturating_add(1).saturating_sub(inner.width),
    )
}

fn color(c: vt100::Color) -> Color {
    match c {
        vt100::Color::Default => Color::Reset,
        vt100::Color::Idx(i) => Color::Indexed(i),
        vt100::Color::Rgb(r, g, b) => Color::Rgb(r, g, b),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Catalog, Config, Paths, State};
    use crossterm::event::KeyModifiers;
    use std::{cell::RefCell, collections::VecDeque, rc::Rc};

    struct PaintFixture {
        paint: &'static [&'static [u8]],
        inputs: Rc<RefCell<Vec<Vec<u8>>>>,
    }

    impl StreamSource for PaintFixture {
        fn connect(&self, address: &str, _: bool, _: Grid) -> Result<Box<dyn TerminalStream>> {
            assert_eq!(address, "t1");
            Ok(Box::new(PaintedStream {
                paint: RefCell::new(self.paint.iter().copied().collect()),
                inputs: self.inputs.clone(),
            }))
        }
    }

    struct PaintedStream {
        paint: RefCell<VecDeque<&'static [u8]>>,
        inputs: Rc<RefCell<Vec<Vec<u8>>>>,
    }

    impl TerminalStream for PaintedStream {
        fn input(&self, bytes: Vec<u8>) {
            self.inputs.borrow_mut().push(bytes);
        }
        fn resize(&self, _: Grid) {}
        fn poll(&self) -> Result<Option<Update>> {
            Ok(self
                .paint
                .borrow_mut()
                .pop_front()
                .map(|bytes| Update::Paint(bytes.to_vec())))
        }
    }

    fn live_app() -> (App, Rect, Rect) {
        let home = PathBuf::from("/fixture");
        let paths = Paths::new(home.clone(), &home, &home);
        let mut app = App::new(
            Catalog::new(&paths, Config::default(), State::default(), vec![], vec![]),
            home,
        );
        app.open_terminal(
            OpenedTerminal {
                address: "t1".into(),
                name: "test".into(),
                cwd: None,
            },
            false,
        );
        let area = Rect::new(0, 0, 80, 16);
        let inner = Block::bordered().inner(app.panes(area).1);
        (app, area, inner)
    }

    fn left_mouse(kind: fn(MouseButton) -> MouseEventKind, inner: Rect, x: u16) -> MouseEvent {
        MouseEvent {
            kind: kind(MouseButton::Left),
            column: inner.x + x,
            row: inner.y,
            modifiers: KeyModifiers::NONE,
        }
    }

    #[test]
    fn links_survive_focus_reconnect_repaint() {
        let (mut app, area, inner) = live_app();
        let mut fixture = PaintFixture {
            paint: &[b"\x1b]8;;https://example.org\x07go\x1b]8;;\x07 \x1b]8;;old\x07old\x1b]8;;\x07 \x1b]8;;gone\x07gone\x1b]8;;\x07"],
            inputs: Rc::default(),
        };
        app.focus = Focus::List;
        app.sync_stream(&fixture, area);
        app.poll_stream();
        let down = left_mouse(MouseEventKind::Down, inner, 0);
        assert_eq!(
            app.live.as_ref().unwrap().link_at(down, inner),
            Some(((0, 0), "https://example.org"))
        );

        app.focus = Focus::Terminal;
        fixture.paint = &[
            b"\x18\x1b[!p\x1b[H\x1b[2J",
            b"go new gone\x1b[?90",
            b"01l\x1b[1;8Hgone",
        ];
        app.sync_stream(&fixture, area);
        app.poll_stream();
        let pane = app.live.as_ref().unwrap();
        assert_eq!(
            pane.link_at(left_mouse(MouseEventKind::Down, inner, 3), inner),
            None
        );
        assert_eq!(
            pane.link_at(left_mouse(MouseEventKind::Down, inner, 7), inner),
            None
        );
        assert_eq!(app.mouse(down, area), None);
        assert_eq!(
            app.mouse(left_mouse(MouseEventKind::Up, inner, 0), area),
            Some(super::super::Action::OpenLink("https://example.org".into()))
        );
    }

    #[test]
    fn dragging_from_a_link_replays_the_terminal_gesture() {
        let (mut app, area, inner) = live_app();
        let fixture = PaintFixture {
            paint: &[b"\x1b[?1002h\x1b[?1006h\x1b]8;;relative\x07go\x1b]8;;\x07"],
            inputs: Rc::default(),
        };
        app.sync_stream(&fixture, area);
        app.poll_stream();
        app.mouse(left_mouse(MouseEventKind::Down, inner, 0), area);
        assert!(fixture.inputs.borrow().is_empty());
        app.mouse(left_mouse(MouseEventKind::Drag, inner, 1), area);
        app.mouse(left_mouse(MouseEventKind::Up, inner, 0), area);
        assert_eq!(
            *fixture.inputs.borrow(),
            [
                b"\x1b[<0;1;1M".to_vec(),
                b"\x1b[<32;2;1M".to_vec(),
                b"\x1b[<0;1;1m".to_vec()
            ]
        );
        fixture.inputs.borrow_mut().clear();
        app.mouse(left_mouse(MouseEventKind::Down, inner, 0), area);
        assert_eq!(
            app.mouse(left_mouse(MouseEventKind::Up, inner, 1), area),
            None
        );
        assert_eq!(
            *fixture.inputs.borrow(),
            [b"\x1b[<0;1;1M".to_vec(), b"\x1b[<0;2;1m".to_vec()]
        );
    }

    struct Stream;

    impl TerminalStream for Stream {
        fn input(&self, _: Vec<u8>) {}
        fn resize(&self, _: Grid) {}
        fn poll(&self) -> Result<Option<Update>> {
            Ok(None)
        }
    }

    #[test]
    fn click_uses_links_from_the_rendered_viewport() {
        let size = Grid::new(10, 4);
        let mut pane = LivePane {
            address: "t1".into(),
            name: "test".into(),
            cwd: None,
            observe: false,
            size,
            stream: Some(Box::new(Stream)),
            parser: vt100::Parser::new(size.rows, size.cols, 0),
            repaint: None,
            link_press: None,
            keyboard: input::Keyboard::default(),
            waiting: None,
            error: None,
        };
        let inner = Rect::new(20, 10, 5, 2);
        let mut click = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 21,
            row: 11,
            modifiers: KeyModifiers::NONE,
        };
        assert_eq!(pane.link_at(click, inner), None);
        pane.parser
            .process(b"\x1b[4;7H\x1b]8;;file://docs/a.png\x07link\x1b]8;;\x07\x1b[4;10H");
        assert_eq!(
            pane.link_at(click, inner),
            Some(((3, 6), "file://docs/a.png"))
        );
        click.modifiers = KeyModifiers::SHIFT;
        assert_eq!(pane.link_at(click, inner), None);
        click.modifiers = KeyModifiers::NONE;
        click.column = 20;
        assert_eq!(pane.link_at(click, inner), None);
    }
}
