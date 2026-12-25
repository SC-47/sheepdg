//! Keeps the computer from sleeping while an agent works.

use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};

use crate::{
    error::Result,
    i18n::{text, LocalizedContext},
    worker,
};

/// Try Omarchy runs in a virtual machine on a Mac. A lock inside it does not
/// reach macOS, but the Mac app stays awake while Omarchy's Stay Awake is on.
const MAC_PORT: &str = "/dev/virtio-ports/dev.tryomarchy.awake";

/// Turns Stay Awake on until stdin closes, which also happens when sheepdg is
/// killed. Closing the terminal window ends `systemd-inhibit`, which then sends
/// SIGTERM, so signals must not skip the last part. `$1` marks that sheepdg, not the user, turned it on. Every sheepdg
/// shares a lock on `$1.lock`, so only the last one turns it off, and a switch
/// the user has touched since is left alone.
const STAY_AWAKE: &str = r#"
trap '' HUP INT TERM
on="$HOME/.local/state/omarchy/indicators/stay-awake"
exec 9>>"$1.lock"
flock -s 9
if [ ! -f "$on" ]; then
    omarchy-toggle-idle stay-awake && touch -r "$on" "$1"
fi
cat
flock -n -x 9 || exit 0
if [ -f "$1" ]; then
    [ "$on" -nt "$1" ] || omarchy-toggle-idle allow-idle
    rm -f "$1"
fi
"#;

/// Holds the system's sleep lock while it has a child process.
pub struct Awake {
    marker: PathBuf,
    on_mac_vm: bool,
    lock: Option<Child>,
    failed: bool,
}

impl Awake {
    /// Also ends a Stay Awake left on by a sheepdg that was cut off, such as by
    /// a power loss.
    pub fn new(state_dir: &Path) -> Self {
        let mut awake = Self {
            marker: state_dir.join("stay-awake"),
            on_mac_vm: Path::new(MAC_PORT).exists(),
            lock: None,
            failed: false,
        };
        if awake.marker.exists() && awake.set(true).is_ok() {
            awake.release();
        }
        awake
    }

    /// Takes or releases the lock. A failure is reported once, not on every
    /// call, until the lock is no longer wanted.
    pub fn set(&mut self, wanted: bool) -> Result<()> {
        if !wanted {
            self.release();
            self.failed = false;
            return Ok(());
        }
        if self.failed {
            return Ok(());
        }
        if let Some(lock) = &mut self.lock {
            if lock.try_wait()?.is_none() {
                return Ok(());
            }
            // The system refused the lock.
            self.lock = None;
            self.failed = true;
            crate::bail!(text::KEEP_AWAKE_FAILED.diagnostic());
        }
        let lock = self
            .command()
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .localized_context(|| text::KEEP_AWAKE_FAILED);
        self.failed = lock.is_err();
        self.lock = Some(lock?);
        Ok(())
    }

    fn command(&self) -> Command {
        if cfg!(target_os = "macos") {
            let mut command = Command::new("caffeinate");
            command.args(["-i", "cat"]);
            return command;
        }
        let mut command = Command::new("systemd-inhibit");
        command.args([
            "--what=sleep:idle",
            "--mode=block",
            "--who=sheepdg",
            "--why=An agent is working",
        ]);
        if self.on_mac_vm {
            command.args(["sh", "-c", STAY_AWAKE, "sh"].map(OsStr::new));
            command.arg(&self.marker);
        } else {
            command.arg("cat");
        }
        command
    }

    fn release(&mut self) {
        if let Some(mut lock) = self.lock.take() {
            drop(lock.stdin.take());
            worker::reap(lock);
        }
    }
}

impl Drop for Awake {
    fn drop(&mut self) {
        self.release();
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt};

    struct Desk {
        home: tempfile::TempDir,
        on: PathBuf,
        marker: PathBuf,
    }

    impl Desk {
        fn new() -> Self {
            let home = tempfile::tempdir().unwrap();
            let on = home
                .path()
                .join(".local/state/omarchy/indicators/stay-awake");
            fs::create_dir_all(on.parent().unwrap()).unwrap();
            let toggle = home.path().join("omarchy-toggle-idle");
            fs::write(
                &toggle,
                format!(
                    "#!/bin/sh\n[ $1 = stay-awake ] && touch '{0}' || rm -f '{0}'\n",
                    on.display()
                ),
            )
            .unwrap();
            fs::set_permissions(&toggle, fs::Permissions::from_mode(0o755)).unwrap();
            let marker = home.path().join("marker");
            Self { home, on, marker }
        }

        /// Starts a holder and waits until it has taken its place.
        fn hold(&self) -> Child {
            let path = std::env::var("PATH").unwrap();
            let mut child = Command::new("sh")
                .args(["-c", STAY_AWAKE, "sh"])
                .arg(&self.marker)
                .env("HOME", self.home.path())
                .env("PATH", format!("{}:{path}", self.home.path().display()))
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            // `cat` echoes this once the switch is on.
            use std::io::{Read, Write};
            child.stdin.as_mut().unwrap().write_all(b"x").unwrap();
            child.stdout.as_mut().unwrap().read_exact(&mut [0]).unwrap();
            child
        }
    }

    #[test]
    fn stay_awake_ends_when_the_terminal_window_is_closed() {
        let desk = Desk::new();
        let holder = desk.hold();
        for signal in ["-HUP", "-TERM"] {
            let pid = holder.id().to_string();
            assert!(Command::new("kill")
                .args([signal, &pid])
                .status()
                .unwrap()
                .success());
        }
        end(holder);
        assert!(!desk.on.exists() && !desk.marker.exists());
    }

    fn end(mut child: Child) {
        drop(child.stdin.take());
        child.wait().unwrap();
    }

    #[test]
    fn stay_awake_lasts_until_the_last_holder_ends() {
        let desk = Desk::new();
        let (first, second) = (desk.hold(), desk.hold());
        assert!(desk.on.exists());
        end(first);
        assert!(desk.on.exists());
        end(second);
        assert!(!desk.on.exists() && !desk.marker.exists());
    }

    #[test]
    fn stay_awake_turned_on_by_the_user_is_kept() {
        let desk = Desk::new();
        fs::write(&desk.on, "").unwrap();
        end(desk.hold());
        assert!(desk.on.exists());

        // Turned on again by the user while an agent works.
        fs::remove_file(&desk.on).unwrap();
        let holder = desk.hold();
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::remove_file(&desk.on).unwrap();
        fs::write(&desk.on, "").unwrap();
        end(holder);
        assert!(desk.on.exists() && !desk.marker.exists());
    }
}
