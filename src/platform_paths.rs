use std::{
    fs, io,
    path::{Path, PathBuf},
};

#[cfg(not(windows))]
pub(crate) fn home_dir() -> Option<PathBuf> {
    std::env::home_dir().filter(|path| !path.as_os_str().is_empty())
}

#[cfg(target_os = "macos")]
pub(crate) fn base_dirs(home: &Path) -> (Option<PathBuf>, Option<PathBuf>) {
    let support = home.join("Library/Application Support");
    (Some(support.clone()), Some(support))
}

#[cfg(all(unix, not(target_os = "macos")))]
pub(crate) fn base_dirs(home: &Path) -> (Option<PathBuf>, Option<PathBuf>) {
    (
        Some(xdg_dir(
            home,
            std::env::var_os("XDG_CONFIG_HOME"),
            ".config",
        )),
        Some(xdg_dir(
            home,
            std::env::var_os("XDG_DATA_HOME"),
            ".local/share",
        )),
    )
}

#[cfg(all(unix, not(target_os = "macos")))]
fn xdg_dir(home: &Path, value: Option<std::ffi::OsString>, default: &str) -> PathBuf {
    value
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| home.join(default))
}

#[cfg(windows)]
pub(crate) use windows::{base_dirs, home_dir};

#[cfg(windows)]
mod windows {
    use super::*;
    use std::{
        ffi::{c_void, OsString},
        os::windows::ffi::OsStringExt,
        ptr,
    };

    #[repr(C)]
    struct Guid(u32, u16, u16, [u8; 8]);

    const PROFILE: Guid = Guid(
        0x5e6c858f,
        0x0e22,
        0x4760,
        [0x9a, 0xfe, 0xea, 0x33, 0x17, 0xb6, 0x71, 0x73],
    );
    const ROAMING_APP_DATA: Guid = Guid(
        0x3eb685db,
        0x65f9,
        0x4cf6,
        [0xa0, 0x3a, 0xe3, 0xef, 0x65, 0x72, 0x9f, 0x3d],
    );

    #[link(name = "shell32")]
    unsafe extern "system" {
        fn SHGetKnownFolderPath(
            id: *const Guid,
            flags: u32,
            token: *mut c_void,
            path: *mut *mut u16,
        ) -> i32;
    }

    #[link(name = "ole32")]
    unsafe extern "system" {
        fn CoTaskMemFree(path: *mut c_void);
    }

    fn known_folder(id: &Guid) -> Option<PathBuf> {
        let mut path = ptr::null_mut();
        // The shell returns a NUL-terminated UTF-16 string on success and
        // requires CoTaskMemFree for the output even when the call fails.
        unsafe {
            let result = SHGetKnownFolderPath(id, 0, ptr::null_mut(), &mut path);
            let folder = if result == 0 && !path.is_null() {
                let len = (0..).take_while(|&index| *path.add(index) != 0).count();
                let units = std::slice::from_raw_parts(path, len);
                Some(PathBuf::from(OsString::from_wide(units)))
            } else {
                None
            };
            CoTaskMemFree(path.cast());
            folder
        }
    }

    pub(crate) fn home_dir() -> Option<PathBuf> {
        known_folder(&PROFILE)
    }

    pub(crate) fn base_dirs(_home: &Path) -> (Option<PathBuf>, Option<PathBuf>) {
        let roaming = known_folder(&ROAMING_APP_DATA);
        (roaming.clone(), roaming)
    }
}

pub(crate) fn claude_desktop_config(home: &Path) -> PathBuf {
    if cfg!(target_os = "macos") {
        home.join("Library/Application Support/Claude")
    } else {
        home.join(".config/Claude")
    }
}

/// Canonicalize a path and use the ordinary Windows drive spelling when safe.
pub fn canonicalize(path: &Path) -> io::Result<PathBuf> {
    let path = fs::canonicalize(path)?;
    #[cfg(windows)]
    if let Some(plain) = path.to_str().and_then(plain_windows_drive_path) {
        return Ok(PathBuf::from(plain));
    }
    Ok(path)
}

#[cfg(any(windows, test))]
fn plain_windows_drive_path(path: &str) -> Option<&str> {
    let plain = path.strip_prefix(r"\\?\")?;
    // dunce preserves verbatim UNC and device paths.
    let [drive, b':', b'\\', ..] = *plain.as_bytes() else {
        return None;
    };
    (drive.is_ascii_alphabetic()
        && path.encode_utf16().count() <= 260
        && plain[3..]
            .split('\\')
            .filter(|part| !part.is_empty())
            .all(plain_windows_component))
    .then_some(plain)
}

#[cfg(any(windows, test))]
fn plain_windows_component(name: &str) -> bool {
    if name.encode_utf16().count() > 255
        || name.ends_with([' ', '.'])
        || name.bytes().any(|byte| {
            matches!(
                byte,
                0..=31 | b'<' | b'>' | b':' | b'"' | b'/' | b'|' | b'?' | b'*'
            )
        })
    {
        return false;
    }

    let stem = name
        .rsplit_once('.')
        .filter(|(stem, _)| !stem.is_empty())
        .map_or(name, |(stem, _)| stem)
        .trim_end_matches([' ', '.']);
    if stem.len() > 4 {
        return true;
    }
    !matches!(
        stem.to_ascii_uppercase().as_bytes(),
        b"AUX"
            | b"NUL"
            | b"PRN"
            | b"CON"
            | [b'C', b'O', b'M', b'1'..=b'9']
            | [b'L', b'P', b'T', b'1'..=b'9']
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn xdg_dirs_accept_only_absolute_overrides() {
        let home = Path::new("/fixture/home");
        for (default, override_path) in [
            (".config", "/fixture/config"),
            (".local/share", "/fixture/data"),
        ] {
            assert_eq!(
                xdg_dir(home, Some(override_path.into()), default),
                Path::new(override_path)
            );
            for value in [None, Some("".into()), Some("relative/path".into())] {
                assert_eq!(xdg_dir(home, value, default), home.join(default));
            }
        }
    }

    #[test]
    fn windows_prefix_is_stripped_only_for_plain_drive_paths() {
        for (path, expected) in [
            (r"\\?\C:\", r"C:\"),
            (r"\\?\c:\Users\測試\file.txt", r"c:\Users\測試\file.txt"),
        ] {
            assert_eq!(plain_windows_drive_path(path), Some(expected));
        }
        for path in [
            r"C:\work",
            r"\\?\C:relative",
            r"\\?\UNC\server\share\file",
            r"\\?\Volume{1234}\file",
            r"\\?\C:\dir\con .txt",
            r"\\?\C:\dir\trailing.",
            r"\\?\C:\dir\trailing ",
            r"\\?\C:\dir\..\file",
            r"\\?\C:\dir\file:stream",
            r"\\?\C:\dir/file",
        ] {
            assert_eq!(plain_windows_drive_path(path), None, "{path}");
        }
        let long = format!(r"\\?\C:\{}\{}", "🧪".repeat(64), "🧪".repeat(64));
        assert_eq!(plain_windows_drive_path(&long), None);
    }
}
