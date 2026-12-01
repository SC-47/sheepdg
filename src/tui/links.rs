use crate::{error::Result, i18n::text};
use std::path::PathBuf;
#[cfg(unix)]
use std::{
    ffi::OsString,
    os::unix::{ffi::OsStringExt, process::CommandExt},
    path::Path,
    process::{Command, Stdio},
};

fn link_path(target: &str) -> Result<Option<&str>> {
    let scheme = target.split_once(':').filter(|(scheme, _)| {
        scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"+.-".contains(&b))
    });
    let Some((scheme, path)) = scheme else {
        return Ok(Some(target));
    };
    if !scheme.eq_ignore_ascii_case("file") {
        return Ok(None);
    }
    let path = path.split(['?', '#']).next().unwrap_or_default();
    if let Some(authority) = path.strip_prefix("//") {
        let end = authority.find('/').unwrap_or(authority.len());
        let (host, path) = authority.split_at(end);
        if !host.is_empty() && !host.eq_ignore_ascii_case("localhost") {
            return Err(text::REMOTE_FILE_LINK.diagnostic().into());
        }
        return Ok(Some(path));
    }
    Ok(Some(path))
}

#[cfg(unix)]
fn resolve(target: &str, cwd: impl FnOnce() -> Option<PathBuf>) -> Result<Option<OsString>> {
    let Some(path) = link_path(target)? else {
        return Ok((!target.contains('\0')).then(|| target.into()));
    };
    let bytes: Vec<u8> = percent_encoding::percent_decode_str(path).collect();
    if bytes.is_empty() || bytes.contains(&0) {
        return Ok(None);
    }
    let path = OsString::from_vec(bytes);
    if Path::new(&path).is_absolute() {
        Ok(Some(path))
    } else {
        Ok(cwd()
            .filter(|cwd| cwd.is_absolute())
            .map(|cwd| cwd.join(path).into_os_string()))
    }
}

#[cfg(unix)]
pub(super) fn open(target: &str, cwd: impl FnOnce() -> Option<PathBuf>) -> Result<()> {
    let Some(argument) = resolve(target, cwd)? else {
        return Ok(());
    };
    let program = match std::env::consts::OS {
        "linux" => "xdg-open",
        "macos" => "open",
        _ => return Ok(()),
    };
    let mut command = Command::new(program);
    command
        .arg(argument)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: setsid is async-signal-safe and detaches the child from the controlling TTY.
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    if let Ok(mut child) = command.spawn() {
        std::thread::spawn(move || child.wait());
    }
    Ok(())
}

#[cfg(not(unix))]
pub(super) fn open(target: &str, _: impl FnOnce() -> Option<PathBuf>) -> Result<()> {
    link_path(target).map(|_| ())
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU16;

    fn parser(rows: u16, cols: u16) -> vt100::Parser {
        vt100::Parser::new(
            NonZeroU16::new(rows).unwrap(),
            NonZeroU16::new(cols).unwrap(),
            0,
        )
    }

    #[test]
    fn osc8_spans_frames_and_accepts_both_terminators() {
        let mut terminal = parser(2, 12);
        terminal.process(b"a\x1b]8;id=file;file://a");
        terminal.process(b"%20b;c\x1b");
        terminal.process(b"\\xy\x1b]8;;\x07z\x1b]8;;https://example.org\x07!");
        let screen = terminal.screen();
        let link = |col| screen.cell(0, col).unwrap().hyperlink();
        assert_eq!(screen.contents(), "axyz!");
        assert_eq!(link(0), None);
        assert_eq!(link(1), Some("file://a%20b;c"));
        assert_eq!(link(2), link(1));
        assert_eq!(link(3), None);
        assert_eq!(link(4), Some("https://example.org"));
    }

    #[test]
    fn osc8_cells_follow_wrapping_scrolling_and_edits() {
        let mut terminal = parser(2, 4);
        terminal.process("abc\x1b]8;;file:///a\x07界Z\x1b]8;;\x07\r\n".as_bytes());
        let link = |terminal: &vt100::Parser, row, col| {
            terminal
                .screen()
                .cell(row, col)
                .unwrap()
                .hyperlink()
                .map(str::to_owned)
        };
        assert_eq!(terminal.screen().cell(0, 0).unwrap().contents(), "界");
        for col in 0..3 {
            assert_eq!(link(&terminal, 0, col).as_deref(), Some("file:///a"));
        }
        assert_eq!(link(&terminal, 1, 0), None);

        terminal.process(b"\x1b[1;1H\x1b[@");
        assert_eq!(link(&terminal, 0, 0), None);
        assert_eq!(link(&terminal, 0, 3).as_deref(), Some("file:///a"));
        terminal.process(b"\x1b[1;4HZ");
        assert_eq!(link(&terminal, 0, 3), None);
        terminal.process(b"\x1b[2J");
        assert_eq!(link(&terminal, 0, 1), None);
        assert_eq!(link(&terminal, 0, 2), None);
    }

    #[test]
    fn osc8_cells_survive_resize_and_alternate_screen() {
        let mut terminal = parser(2, 8);
        terminal.process(b"\x1b]8;;main\x07go\x1b]8;;\x07\x1b[?1049h");
        terminal.process(b"\x1b]8;;alt\x07go\x1b]8;;\x07");
        assert_eq!(
            terminal.screen().cell(0, 0).unwrap().hyperlink(),
            Some("alt")
        );
        terminal.set_size(NonZeroU16::new(3).unwrap(), NonZeroU16::new(10).unwrap());
        terminal.process(b"\x1b[?1049l");
        assert_eq!(
            terminal.screen().cell(0, 0).unwrap().hyperlink(),
            Some("main")
        );
        terminal.process(b"\x1bc");
        assert_eq!(terminal.screen().cell(0, 0).unwrap().hyperlink(), None);
    }

    #[test]
    fn osc8_wide_overwrite_and_insert_keep_both_halves_in_sync() {
        let mut terminal = parser(1, 6);
        terminal.process("\x1b]8;;old\x07界\r\x1b]8;;new\x07語\x1b]8;;\x07".as_bytes());
        terminal.process(b"\x1b[2G\x1b[@");

        let screen = terminal.screen();
        assert_eq!(screen.cell(0, 0).unwrap().hyperlink(), Some("new"));
        let continuation = screen.cell(0, 1).unwrap();
        assert!(continuation.is_wide_continuation());
        assert_eq!(continuation.hyperlink(), Some("new"));
        assert_eq!(screen.cell(0, 2).unwrap().hyperlink(), None);
    }

    #[test]
    fn osc8_widened_cell_keeps_its_link_after_wrapping() {
        for rows in [1, 2] {
            let mut terminal = parser(rows, 4);
            terminal.process("abc\x1b]8;;heart\x07❤\x1b]8;;\x07\u{fe0f}".as_bytes());

            let screen = terminal.screen();
            assert_eq!(screen.cell(0, 3).unwrap().hyperlink(), None);
            let lead = screen.cell(rows - 1, 0).unwrap();
            assert_eq!(lead.contents(), "❤️");
            assert_eq!(lead.hyperlink(), Some("heart"));
            let continuation = screen.cell(rows - 1, 1).unwrap();
            assert!(continuation.is_wide_continuation());
            assert_eq!(continuation.hyperlink(), Some("heart"));
        }
    }

    #[test]
    fn osc8_link_survives_emoji_presentation_in_one_column() {
        let mut terminal = parser(1, 1);
        terminal.process("\x1b]8;;heart\x07❤\x1b]8;;\x07\u{fe0f}".as_bytes());

        let cell = terminal.screen().cell(0, 0).unwrap();
        assert_eq!(cell.contents(), "❤");
        assert_eq!(cell.hyperlink(), Some("heart"));
    }

    #[test]
    fn restores_missing_links_only_on_matching_cells() {
        let mut previous = parser(1, 12);
        previous.process("\x1b]8;;old\x07界語ab".as_bytes());
        let mut repaint = parser(1, 12);
        repaint.process("界海\x1b[1ma\x1b[0m\x1b]8;;new\x07b\x1b]8;;\x07".as_bytes());

        repaint.restore_hyperlinks(&previous);

        let screen = repaint.screen();
        let link = |col| screen.cell(0, col).unwrap().hyperlink();
        assert_eq!(link(0), Some("old"));
        assert_eq!(link(1), Some("old"));
        assert_eq!(link(2), None);
        assert_eq!(link(3), None);
        assert_eq!(link(4), None);
        assert_eq!(link(5), Some("new"));

        repaint.process("\x1b[?1049h界語ab".as_bytes());
        repaint.restore_hyperlinks(&previous);
        assert_eq!(repaint.screen().cell(0, 0).unwrap().hyperlink(), None);
    }

    #[test]
    fn osc8_discards_an_overlong_target_instead_of_opening_a_truncated_uri() {
        let mut terminal = parser(1, 8);
        terminal.process(b"\x1b]8;;valid\x07a\x1b]8;;");
        terminal.process(&[b'x'; 1100]);
        terminal.process(b"\x07b");
        assert_eq!(
            terminal.screen().cell(0, 0).unwrap().hyperlink(),
            Some("valid")
        );
        assert_eq!(terminal.screen().cell(0, 1).unwrap().hyperlink(), None);
    }

    #[test]
    fn osc8_discards_a_target_at_the_parameter_limit() {
        let mut terminal = parser(1, 8);
        terminal.process(b"\x1b]8;;valid\x07a\x1b]8;;https://example.org");
        terminal.process(&[b';'; 16]);
        terminal.process(b"tail\x07b");

        let screen = terminal.screen();
        assert_eq!(screen.cell(0, 0).unwrap().hyperlink(), Some("valid"));
        assert_eq!(screen.cell(0, 1).unwrap().hyperlink(), None);
    }

    #[test]
    fn osc8_open_link_does_not_leak_into_a_replacement_paint() {
        let mut terminal = parser(1, 8);
        terminal.process(b"\x1b]8;;old\x07old\x18\x1b[!p\x1b[H\x1b[2Jnew");
        assert_eq!(terminal.screen().contents(), "new");
        assert_eq!(terminal.screen().cell(0, 0).unwrap().hyperlink(), None);
    }

    #[test]
    fn rejects_file_uris_with_remote_authorities() {
        use super::{open, text};
        use crate::i18n::Language;

        for target in [
            "file://host/path",
            "file://localhost.example/path",
            "file://host",
        ] {
            let error = open(target, || {
                panic!("remote link consulted the local directory")
            })
            .unwrap_err();
            for language in [Language::English, Language::TraditionalChinese] {
                assert_eq!(
                    language.error(error.as_ref()),
                    text::REMOTE_FILE_LINK.get(language)
                );
            }
        }
    }

    #[test]
    #[cfg(unix)]
    fn resolves_file_uris_and_relative_paths() {
        use super::{resolve, PathBuf};
        use std::ffi::OsStr;

        let cwd = || Some(PathBuf::from("/work/project"));
        for (target, expected) in [
            ("file:///tmp/my%20file%23.png", "/tmp/my file#.png"),
            ("file://localhost/tmp/a%2Bb.png", "/tmp/a+b.png"),
            ("FILE://LOCALHOST/tmp/file", "/tmp/file"),
            ("file:docs/%E7%BE%8A.png", "/work/project/docs/羊.png"),
            ("docs/100%.png", "/work/project/docs/100%.png"),
            ("-example.png", "/work/project/-example.png"),
            (
                "https://example.org/a%20b?q=%23",
                "https://example.org/a%20b?q=%23",
            ),
        ] {
            assert_eq!(
                resolve(target, cwd).unwrap().as_deref(),
                Some(OsStr::new(expected))
            );
        }
        assert_eq!(resolve("file:///tmp/%00", cwd).unwrap(), None);
        assert_eq!(resolve("docs/relative.png", || None).unwrap(), None);
    }
}
