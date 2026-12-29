use std::{num::NonZeroU16, path::PathBuf};

use crossterm::event::{KeyEvent, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{
    layout::{Position, Rect},
    style::{Color, Modifier, Style},
    text::Span,
    widgets::{Block, Paragraph},
    Frame,
};

use super::{input, links, shell_target, Action, App, Focus, LaunchTarget, Row};
use crate::i18n::{explain, text};
use crate::{
    error::Result,
    stream::{Grid, StreamSource, TerminalStream, Update},
    ListedConversation, OpenedTerminal, SessionKey,
};

pub(super) struct LivePane {
    pub(super) address: String,
    name: String,
    cwd: Option<PathBuf>,
    size: Grid,
    observe: bool,
    observed_size: Option<Grid>,
    next_paint_size: Option<Grid>,
    stream: Option<Box<dyn TerminalStream>>,
    parser: vt100::Parser,
    /// What was typed before the first paint, which sets the program's input modes.
    early_input: Option<Vec<PaneInput>>,
    link_press: Option<LinkPress>,
    keyboard: input::Keyboard,
    error: Option<crate::error::Error>,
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
    /// Move the keyboard into a conversation, and start it first if it is not running.
    pub(super) fn open_conversation(&mut self, key: SessionKey) -> Option<Action> {
        let Some(terminal) = self.conversation(&key).as_ref().and_then(running_terminal) else {
            return Some(Action::Launch(LaunchTarget::Open(key)));
        };
        self.focus_terminal(terminal);
        None
    }

    pub(super) fn selected_terminal(&self) -> Option<OpenedTerminal> {
        if self.page.is_some() {
            return None;
        }
        if let Some(opened) = &self.opened {
            return Some(opened.clone());
        }
        match self.selected()? {
            Row::Shell { terminal, .. } => Some(shell_target(terminal)),
            Row::Conversation { entry, .. } => running_terminal(&entry),
            _ => None,
        }
    }

    pub fn open_terminal(&mut self, opened: OpenedTerminal, new_session: bool) {
        // A new or incognito session can have no catalog row. Keep its
        // viewer associated with the launch folder until selection changes.
        if new_session {
            let selected = self.selected();
            let folder = selected.as_ref().and_then(Row::folder);
            let group = selected.as_ref().and_then(Row::group);
            if let Some(index) = self.rows().iter().position(|row| {
                matches!(row,
                Row::Folder(path, member) if Some(*path) == folder && *member == group)
            }) {
                self.selected = index;
            }
        }
        self.focus_terminal(opened);
    }

    pub fn select_opened_shell(&mut self, address: &str) {
        if self
            .opened
            .as_ref()
            .is_none_or(|opened| opened.address != address)
        {
            return;
        }
        let rows = self.rows();
        let group = rows.get(self.selected).and_then(Row::group);
        let shell = |row: &&Row<'_>| matches!(row, Row::Shell { terminal, .. } if terminal.address == address);
        let index = rows
            .iter()
            .enumerate()
            .filter(|(_, row)| shell(row))
            .min_by_key(|(_, row)| row.group() != group)
            .map(|(index, _)| index);
        if let Some(index) = index {
            self.selected = index;
            self.opened = None;
        }
    }

    pub(super) fn focus_terminal(&mut self, opened: OpenedTerminal) {
        let rows = self.rows();
        let group = rows.get(self.selected).and_then(Row::group);
        let target = rows
            .iter()
            .enumerate()
            .filter(|(_, row)| row.address() == Some(&opened.address))
            .min_by_key(|(_, row)| row.group() != group);
        let is_shell = matches!(target, Some((_, Row::Shell { .. })));
        if let Some((index, _)) = target {
            self.selected = index;
        }
        // The program takes the size of the viewer that was used last, so take
        // it back from another device. A failed connection is tried again.
        self.live = self
            .live
            .take()
            .filter(|live| live.address != opened.address || !live.failed());
        if let Some(live) = &self.live {
            live.claim_size();
        }
        self.opened = (!is_shell).then_some(opened);
        self.focus = Focus::Terminal;
    }

    /// Watch the selected terminal until the user moves the keyboard into it.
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
                live.resize(size);
                return;
            }
        }
        // Keep showing the last screen while the new attachment sends its first paint.
        let parser = self
            .live
            .take()
            .filter(|live| live.address == target.address)
            .map_or_else(|| new_parser(size), |live| live.parser);
        let (stream, error) = match source.connect(&target.address, size, observe) {
            Ok(stream) => (Some(stream), None),
            Err(error) => (None, Some(error)),
        };
        self.live = Some(LivePane {
            address: target.address,
            name: target.name,
            cwd: target.cwd,
            size,
            observe,
            observed_size: None,
            next_paint_size: Some(size),
            stream,
            parser,
            early_input: Some(Vec::new()),
            link_press: None,
            keyboard: input::Keyboard::default(),
            error,
        });
    }

    /// Limit each batch so continuous terminal output cannot starve input.
    pub fn poll_stream(&mut self) -> (bool, Option<Action>) {
        let Some(live) = self.live.as_mut() else {
            return (false, None);
        };
        let mut changed = false;
        for _ in 0..32 {
            match live.poll() {
                Ok(Some(Update::Paint(bytes))) => {
                    live.paint(&bytes);
                    changed = true;
                }
                Ok(Some(Update::Size(size))) => {
                    live.observed_size = Some(size);
                    live.next_paint_size = Some(size);
                    changed = true;
                }
                Ok(Some(Update::End(reason))) => {
                    let reason = if reason == "closed" {
                        text::CLOSED.get()
                    } else {
                        &reason
                    };
                    self.status(text::terminal_ended(reason).get());
                    self.live = None;
                    self.opened = None;
                    self.focus = Focus::List;
                    return (true, Some(Action::Refresh));
                }
                Ok(None) => break,
                Err(error) => {
                    live.stream = None;
                    live.error = Some(error);
                    return (true, None);
                }
            }
        }
        (changed, None)
    }
}

impl LivePane {
    fn paint(&mut self, bytes: &[u8]) {
        if let Some(size) = self.next_paint_size.take() {
            self.parser = new_parser(size);
            self.keyboard = input::Keyboard::default();
        }
        self.keyboard.process(bytes);
        self.parser.process(bytes);
        if let Some(early) = self.early_input.take() {
            if !self.observe && self.parser.screen().size() != parser_dimensions(self.size) {
                self.claim_size();
                self.resize_parser();
            }
            for event in early {
                self.send(event);
            }
        }
    }

    fn resize(&mut self, size: Grid) {
        if self.size == size {
            return;
        }
        self.size = size;
        // The first paint is drawn for the size of the attach request.
        if !self.observe && self.early_input.is_none() {
            self.claim_size();
            self.resize_parser();
        }
    }

    fn resize_parser(&mut self) {
        let (rows, cols) = parser_dimensions(self.size);
        self.parser.set_size(rows, cols);
    }

    fn claim_size(&self) {
        if let Some(stream) = self.stream.as_ref().filter(|_| !self.observe) {
            stream.resize(self.size);
        }
    }

    pub(super) fn failed(&self) -> bool {
        self.stream.is_none()
    }

    fn poll(&self) -> Result<Option<Update>> {
        self.stream
            .as_ref()
            .map_or(Ok(None), |stream| stream.poll())
    }

    fn send(&mut self, event: PaneInput) {
        let Some(stream) = &self.stream else {
            return;
        };
        if let Some(early) = &mut self.early_input {
            early.push(event);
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

    fn link_at(&self, event: MouseEvent, inner: Rect) -> Option<((u16, u16), String)> {
        let pos = Position::new(event.column, event.row);
        if self.failed() || !event.modifiers.is_empty() || !inner.contains(pos) {
            return None;
        }
        let screen = self.parser.screen();
        let position = (pos.y - inner.y, pos.x - inner.x);
        let target = links::target_at(screen, position.0, position.1, self.cwd.as_deref())?;
        Some((position, target))
    }

    /// `typing` is whether the program has the keyboard, and so the mouse.
    pub(super) fn link_mouse(&mut self, event: MouseEvent, inner: Rect, typing: bool) -> LinkMouse {
        if let Some(press) = self.link_press.take() {
            if event.kind == MouseEventKind::Up(MouseButton::Left)
                && event.column == press.event.column
                && event.row == press.event.row
                && self
                    .link_at(event, inner)
                    .is_some_and(|(position, target)| {
                        position == press.position && target == press.target
                    })
            {
                return LinkMouse::Open(press.target);
            }
            if typing {
                self.mouse(press.event, press.inner);
            }
        }
        if event.kind == MouseEventKind::Down(MouseButton::Left) {
            if let Some((position, target)) = self.link_at(event, inner) {
                self.link_press = Some(LinkPress {
                    event,
                    inner,
                    position,
                    target,
                });
                return LinkMouse::Pending;
            }
        }
        LinkMouse::PassThrough
    }

    pub(super) fn render(&self, frame: &mut Frame<'_>, area: Rect, block: Block, typing: bool) {
        let inner = block.inner(area);
        let title = pane_title(&self.name, typing, inner, self.observed_size);
        frame.render_widget(block.title(title), area);
        if let Some(error) = &self.error {
            let message = text::connect_failed(explain(error)).get();
            frame.render_widget(Paragraph::new(message).wrap(Default::default()), inner);
            return;
        }
        let screen = self.parser.screen();
        // A watched terminal taller than the pane shows its last rows, where
        // the program's prompt and newest output are.
        let top = screen.size().0.get().saturating_sub(inner.height);
        for y in 0..inner.height {
            for x in 0..inner.width {
                let Some(cell) = screen.cell(top + y, x) else {
                    continue;
                };
                if cell.is_wide_continuation() {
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
                    target.set_symbol(cell.contents());
                }
                target.set_style(style);
            }
        }
        if typing && !screen.hide_cursor() && !inner.is_empty() {
            let (y, x) = screen.cursor_position();
            frame.set_cursor_position((
                inner.x + x.min(inner.width - 1),
                inner.y + y.min(inner.height - 1),
            ));
        }
    }
}

fn pane_title(name: &str, typing: bool, inner: Rect, observed_size: Option<Grid>) -> String {
    let mode = if typing { text::INPUT } else { text::WATCH }.get();
    let mut title = format!(" {mode} · {name} ");
    let Some(size) = observed_size.filter(|size| {
        !typing && (inner.width.abs_diff(size.cols) > 2 || inner.height.abs_diff(size.rows) > 2)
    }) else {
        return title;
    };
    let dimensions = format!("· {}×{} ", size.cols, size.rows);
    let width = Span::raw(title.as_str()).width() + Span::raw(dimensions.as_str()).width();
    let available = usize::from(inner.width);
    if width <= available {
        title.push_str(&dimensions);
        let reason = text::WATCH_SIZE_REASON.get();
        let reason_width = Span::raw("·  ").width() + Span::raw(reason).width();
        if width + reason_width <= available {
            title.push_str("· ");
            title.push_str(reason);
            title.push(' ');
        }
    }
    title
}

fn running_terminal(entry: &ListedConversation<'_>) -> Option<OpenedTerminal> {
    let terminal = entry.terminal?;
    Some(OpenedTerminal {
        address: terminal.address.clone(),
        name: terminal
            .name
            .clone()
            .unwrap_or_else(|| terminal.address.clone()),
        cwd: Some(
            terminal
                .current_dir()
                .unwrap_or(&entry.conversation.folder)
                .to_owned(),
        ),
    })
}

fn new_parser(size: Grid) -> vt100::Parser {
    let (rows, cols) = parser_dimensions(size);
    vt100::Parser::new(rows, cols, 0)
}

fn parser_dimensions(size: Grid) -> (NonZeroU16, NonZeroU16) {
    (
        NonZeroU16::new(size.rows).unwrap_or(NonZeroU16::MIN),
        NonZeroU16::new(size.cols).unwrap_or(NonZeroU16::MIN),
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
    use crate::{Catalog, Paths, State};
    use crossterm::event::KeyModifiers;
    use std::{cell::RefCell, rc::Rc};

    #[test]
    fn watching_title_uses_the_grid_and_fits_optional_text_in_both_languages() {
        use crate::i18n::Language;

        for (language, base, reason) in [
            (
                Language::English,
                "Watching · claude-2",
                "sized by the device using it",
            ),
            (
                Language::TraditionalChinese,
                "監看 · claude-2",
                "尺寸跟隨操作中的裝置",
            ),
        ] {
            language.show();
            let title = |width, height, size| {
                pane_title("claude-2", false, Rect::new(0, 0, width, height), size)
            };
            assert_eq!(title(70, 24, Some(Grid::new(70, 24))), format!(" {base} "));
            assert_eq!(title(70, 24, Some(Grid::new(68, 22))), format!(" {base} "));
            assert_eq!(title(70, 24, None), format!(" {base} "));
            // A terminal larger than the pane is cut off, so it is noted too.
            assert_eq!(
                title(70, 24, Some(Grid::new(200, 120))),
                format!(" {base} · 200×120 · {reason} ")
            );
            assert_eq!(
                title(70, 24, Some(Grid::new(44, 17))),
                format!(" {base} · 44×17 · {reason} ")
            );

            // Height alone can trigger the note, even on a narrow pane.
            let size = Some(Grid::new(44, 17));
            let with_size = format!(" {base} · 44×17 ");
            let full = format!(" {base} · 44×17 · {reason} ");
            let width = |text: &str| unicode_width::UnicodeWidthStr::width(text) as u16;
            assert_eq!(title(width(&full), 24, size), full);
            assert_eq!(title(width(&full) - 1, 24, size), with_size);
            assert_eq!(title(width(&with_size), 24, size), with_size);
            assert_eq!(title(width(&with_size) - 1, 24, size), format!(" {base} "));
        }
    }

    struct PaintFixture {
        paint: &'static [u8],
        inputs: Rc<RefCell<Vec<Vec<u8>>>>,
    }

    impl StreamSource for PaintFixture {
        fn connect(&self, address: &str, _: Grid, _: bool) -> Result<Box<dyn TerminalStream>> {
            assert_eq!(address, "t1");
            Ok(Box::new(PaintedStream {
                paint: std::cell::Cell::new(Some(self.paint)),
                inputs: self.inputs.clone(),
            }))
        }
    }

    struct PaintedStream {
        paint: std::cell::Cell<Option<&'static [u8]>>,
        inputs: Rc<RefCell<Vec<Vec<u8>>>>,
    }

    impl TerminalStream for PaintedStream {
        fn input(&self, bytes: Vec<u8>) {
            self.inputs.borrow_mut().push(bytes);
        }
        fn resize(&self, _: Grid) {}
        fn poll(&self) -> Result<Option<Update>> {
            Ok(self.paint.take().map(|bytes| Update::Paint(bytes.to_vec())))
        }
    }

    fn live_app() -> (App, Rect, Rect) {
        let home = PathBuf::from("/fixture");
        let paths = Paths::new(home.clone(), &home, &home);
        let mut app = App::new(Catalog::new(&paths, State::default(), vec![], vec![]), home);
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
    fn dragging_from_a_link_replays_the_terminal_gesture() {
        let (mut app, area, inner) = live_app();
        let fixture = PaintFixture {
            paint: b"\x1b[?1002h\x1b[?1006hhttps://a.io",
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

    #[test]
    fn only_a_plain_click_on_a_linked_cell_opens_the_link() {
        let (mut app, area, inner) = live_app();
        let fixture = PaintFixture {
            paint: b"\x1b[2;3Hhttps://a.io",
            inputs: Rc::default(),
        };
        app.sync_stream(&fixture, area);
        app.poll_stream();
        let mut click = |x, y, modifiers| {
            for kind in [MouseEventKind::Down, MouseEventKind::Up] {
                let mouse = MouseEvent {
                    modifiers,
                    row: inner.y + y,
                    ..left_mouse(kind, inner, x)
                };
                if let Some(action) = app.mouse(mouse, area) {
                    return Some(action);
                }
            }
            None
        };
        let link = Some(Action::OpenLink("https://a.io".into()));
        assert_eq!(click(2, 1, KeyModifiers::NONE), link);
        assert_eq!(click(13, 1, KeyModifiers::NONE), link);
        assert_eq!(click(1, 1, KeyModifiers::NONE), None);
        assert_eq!(click(2, 0, KeyModifiers::NONE), None);
        assert_eq!(click(2, 1, KeyModifiers::SHIFT), None);
    }
}
