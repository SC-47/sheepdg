//! Wakes the catalog reloader when session files or Herdr panes change, so it
//! does not have to poll them every second.

use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc::Sender,
    Arc,
};

use crate::{HcClient, Paths};

/// Why the reload loop woke up.
pub(crate) enum Wake {
    Request(bool),
    /// Sent only where session files can be watched (Linux).
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    Files,
    Panes,
}

/// Starts the watchers. The returned flag stays true while both session files
/// and panes are watched; once it is false the caller must poll instead.
pub(crate) fn start(paths: &Paths, hc: &HcClient, wake: &Sender<Wake>) -> Arc<AtomicBool> {
    let live = Arc::new(AtomicBool::new(true));
    if !files::start(paths, wake.clone(), live.clone()) || !panes(hc, wake.clone(), live.clone()) {
        live.store(false, Ordering::Relaxed);
    }
    live
}

/// Follows `hc events`. Every event may change the pane list, so each one wakes
/// the reloader, which compares the list before rebuilding anything.
fn panes(hc: &HcClient, wake: Sender<Wake>, live: Arc<AtomicBool>) -> bool {
    use std::{
        io::{BufRead, BufReader},
        process::{Command, Stdio},
    };
    let Ok(mut child) = Command::new(&hc.executable)
        .args(["events", "--json"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    let Some(stdout) = child.stdout.take() else {
        return false;
    };
    let spawned = std::thread::Builder::new()
        .name("pane-events".into())
        .stack_size(128 * 1024)
        .spawn(move || {
            let mut lines = BufReader::new(stdout).lines();
            // The first line is the current list; only later lines are changes.
            let mut first = true;
            while let Some(Ok(line)) = lines.next() {
                if first {
                    first = false;
                    if line.contains("\"error\"") {
                        break;
                    }
                    continue;
                }
                if wake.send(Wake::Panes).is_err() {
                    let _ = child.kill();
                    let _ = child.wait();
                    return;
                }
            }
            // Herdr went away or does not stream events: fall back to polling.
            live.store(false, Ordering::Relaxed);
            let _ = wake.send(Wake::Panes);
            let _ = child.kill();
            let _ = child.wait();
        });
    spawned.is_ok()
}

#[cfg(target_os = "linux")]
mod files {
    use std::{
        ffi::CString,
        os::unix::ffi::OsStrExt,
        path::{Path, PathBuf},
        sync::{
            atomic::{AtomicBool, Ordering},
            mpsc::Sender,
            Arc,
        },
    };

    use super::Wake;
    use crate::Paths;

    const MASK: u32 = libc::IN_MODIFY
        | libc::IN_CLOSE_WRITE
        | libc::IN_CREATE
        | libc::IN_DELETE
        | libc::IN_MOVED_FROM
        | libc::IN_MOVED_TO
        | libc::IN_DELETE_SELF
        | libc::IN_MOVE_SELF;

    pub(super) fn start(paths: &Paths, wake: Sender<Wake>, live: Arc<AtomicBool>) -> bool {
        // SAFETY: inotify_init1 has no memory-safety preconditions.
        let fd = unsafe { libc::inotify_init1(libc::IN_CLOEXEC) };
        if fd < 0 {
            return false;
        }
        let roots = Roots::new(paths);
        roots.watch(fd);
        std::thread::Builder::new()
            .name("file-events".into())
            .stack_size(128 * 1024)
            .spawn(move || {
                let mut buffer = [0_u8; 4096];
                loop {
                    // SAFETY: the buffer is valid for writes of its length.
                    let read = unsafe { libc::read(fd, buffer.as_mut_ptr().cast(), buffer.len()) };
                    if read <= 0 {
                        if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted
                        {
                            continue;
                        }
                        break;
                    }
                    // A new or removed directory may need a watch of its own.
                    if events(&buffer[..read as usize]).any(|mask| {
                        mask & (libc::IN_ISDIR | libc::IN_IGNORED | libc::IN_Q_OVERFLOW) != 0
                    }) {
                        roots.watch(fd);
                    }
                    if wake.send(Wake::Files).is_err() {
                        break;
                    }
                }
                live.store(false, Ordering::Relaxed);
                // SAFETY: the descriptor belongs to this thread and is closed once.
                unsafe { libc::close(fd) };
            })
            .is_ok()
    }

    fn events(buffer: &[u8]) -> impl Iterator<Item = u32> + '_ {
        const HEADER: usize = std::mem::size_of::<libc::inotify_event>();
        let mut offset = 0;
        std::iter::from_fn(move || {
            let header = buffer.get(offset..offset + HEADER)?;
            // SAFETY: the kernel writes whole events; read_unaligned copies one header.
            let event: libc::inotify_event =
                unsafe { std::ptr::read_unaligned(header.as_ptr().cast()) };
            offset += HEADER + event.len as usize;
            Some(event.mask)
        })
    }

    /// The directories whose contents feed the catalog. Watches are not
    /// recursive, so each nested session directory is watched on its own.
    struct Roots {
        flat: Vec<PathBuf>,
        nested: Vec<(PathBuf, usize)>,
    }

    impl Roots {
        fn new(paths: &Paths) -> Self {
            let mut flat = vec![paths.claude_home.clone(), paths.codex_home.clone()];
            flat.extend(paths.config_file.parent().map(Path::to_owned));
            flat.push(paths.data_dir.clone());
            Self {
                flat,
                nested: vec![
                    (paths.claude_home.join("projects"), crate::claude::DEPTH),
                    (paths.codex_home.join("sessions"), usize::MAX),
                    (paths.codex_home.join("archived_sessions"), usize::MAX),
                ],
            }
        }

        /// Adds watches for every directory that exists now. A directory that
        /// does not exist yet is covered by watching its nearest ancestor, whose
        /// creation event triggers another call. Watching twice is harmless.
        fn watch(&self, fd: i32) {
            for directory in &self.flat {
                add(fd, directory);
            }
            for (root, depth) in &self.nested {
                let mut pending = vec![(root.clone(), *depth)];
                while let Some((directory, depth)) = pending.pop() {
                    if !add(fd, &directory) {
                        continue;
                    }
                    if depth > 1 {
                        for entry in std::fs::read_dir(&directory)
                            .into_iter()
                            .flatten()
                            .flatten()
                        {
                            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                                pending.push((entry.path(), depth - 1));
                            }
                        }
                    }
                }
            }
        }
    }

    fn add(fd: i32, directory: &Path) -> bool {
        let mut target = directory;
        loop {
            if target.is_dir() {
                break;
            }
            match target.parent() {
                Some(parent) => target = parent,
                None => return false,
            }
        }
        let Ok(path) = CString::new(target.as_os_str().as_bytes()) else {
            return false;
        };
        // SAFETY: `path` is a valid NUL-terminated string for the call.
        let added = unsafe { libc::inotify_add_watch(fd, path.as_ptr(), MASK) } >= 0;
        added && target == directory
    }
}

#[cfg(not(target_os = "linux"))]
mod files {
    use std::sync::{atomic::AtomicBool, mpsc::Sender, Arc};

    pub(super) fn start(_: &crate::Paths, _: Sender<super::Wake>, _: Arc<AtomicBool>) -> bool {
        false
    }
}
