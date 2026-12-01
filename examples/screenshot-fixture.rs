//! Create invented transcripts for the screenshot tapes.
mod support;

#[cfg(unix)]
mod unix {
    use std::{
        env, fs,
        os::unix::fs::{symlink, DirBuilderExt, PermissionsExt},
        path::Path,
    };

    use sheepdg::{
        ensure,
        error::{Context, Result},
    };

    struct Session {
        agent: Agent,
        id: &'static str,
        project: Project,
        en: Transcript,
        zh: Transcript,
    }

    enum Agent {
        Claude,
        Codex,
    }

    enum Project {
        Chat,
        Ferristep,
        Steplore,
        Bopopin,
    }

    type Transcript = (&'static str, &'static str, &'static str);

    const RUNNING_SESSION_ID: &str = "algorithm-design";

    const SESSIONS: &[Session] = &[
        Session {
            agent: Agent::Claude,
            id: "course-planning",
            project: Project::Ferristep,
            en: (
                "Course planning",
                "Let's talk through the next part of the course.",
                "I outlined a few possible directions to start from.",
            ),
            zh: (
                "課程規劃",
                "一起討論接下來的課程規劃。",
                "我整理了幾個可能的方向，可以挑一個開始。",
            ),
        },
        Session {
            agent: Agent::Codex,
            id: RUNNING_SESSION_ID,
            project: Project::Steplore,
            en: (
                "Algorithm design",
                "Let's talk through the algorithm design.",
                "I listed a few approaches and their trade-offs.",
            ),
            zh: (
                "演算法設計",
                "一起討論演算法的設計。",
                "我列出了幾種做法和各自的取捨。",
            ),
        },
        Session {
            agent: Agent::Claude,
            id: "keyboard-input",
            project: Project::Bopopin,
            en: (
                "Keyboard input",
                "Let's look at how keyboard input is handled.",
                "I summarized the current approach and what could improve.",
            ),
            zh: (
                "鍵盤輸入",
                "一起看看鍵盤輸入的處理方式。",
                "我整理了目前的做法，以及可以改進的地方。",
            ),
        },
        Session {
            agent: Agent::Claude,
            id: "tool-comparison",
            project: Project::Chat,
            en: (
                "Tool comparison",
                "Compare two tools for me.",
                "I compared them from a few angles.",
            ),
            zh: (
                "技術比較",
                "幫我比較兩個工具的差異。",
                "我從幾個面向整理了比較。",
            ),
        },
        Session {
            agent: Agent::Codex,
            id: "project-summary",
            project: Project::Chat,
            en: (
                "Project summary",
                "Write a short project summary for me.",
                "I gave a few versions of different lengths.",
            ),
            zh: (
                "專案簡介",
                "幫我寫一段專案簡介。",
                "我提供了幾個不同長度的版本。",
            ),
        },
    ];

    fn json_string(value: impl serde::Serialize) -> Result<String> {
        Ok(serde_json::to_string(&value)?)
    }

    fn write_executable(path: &Path, script: &str) -> Result<()> {
        fs::write(path, script)?;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
        Ok(())
    }

    fn seed(root: &Path, language: &str) -> Result<()> {
        let english = language == "en";
        let chat = root.join("home/Projects/chat");
        let repositories = root.join("home/Repositories");
        let ferristep = repositories.join("ferristep");
        let steplore = repositories.join("steplore");
        let bopopin = repositories.join("bopopin");
        for folder in [
            chat.join("incognito"),
            ferristep.clone(),
            steplore.clone(),
            bopopin.clone(),
            root.join("claude/projects/demo"),
            root.join("codex/sessions"),
            root.join("data/sheepdg"),
            root.join("config"),
            root.join("cache"),
            root.join("state"),
            root.join("runtime"),
            root.join("tmp"),
            root.join("bin"),
        ] {
            fs::create_dir_all(folder.parent().unwrap())?;
            fs::DirBuilder::new().mode(0o700).create(folder)?;
        }
        fs::create_dir(root.join("config/sheepdg"))?;
        fs::write(
            root.join("config/sheepdg/config.toml"),
            format!("language = \"{language}\"\n"),
        )?;

        let mut index = String::new();
        for (position, session) in SESSIONS.iter().enumerate() {
            let (title, user, reply) = if english { session.en } else { session.zh };
            let folder = match session.project {
                Project::Chat => &chat,
                Project::Ferristep => &ferristep,
                Project::Steplore => &steplore,
                Project::Bopopin => &bopopin,
            };
            let timestamp = format!("2026-11-{:02}T09:00:00Z", 28 - position);
            let id = session.id;
            let cwd = json_string(folder)?;
            let title = json_string(title)?;
            let user = json_string(user)?;
            let reply = json_string(reply)?;
            if id == RUNNING_SESSION_ID {
                fs::write(
                    root.join("stream.json"),
                    format!(r#"["{language}", {user}, {reply}]"#),
                )?;
            }
            match session.agent {
                Agent::Claude => fs::write(
                    root.join(format!("claude/projects/demo/{id}.jsonl")),
                    format!(
                        r#"{{"type": "ai-title", "sessionId": "{id}", "aiTitle": {title}}}
{{"type": "user", "sessionId": "{id}", "cwd": {cwd}, "entrypoint": "cli", "timestamp": "{timestamp}", "message": {{"content": {user}}}}}
{{"type": "assistant", "sessionId": "{id}", "message": {{"content": {reply}}}}}
"#,
                    ),
                )?,
                Agent::Codex => {
                    fs::write(
                        root.join(format!("codex/sessions/rollout-{id}.jsonl")),
                        format!(
                            r#"{{"type": "session_meta", "payload": {{"id": "{id}", "cwd": {cwd}, "timestamp": "{timestamp}", "source": "cli"}}}}
{{"type": "event_msg", "payload": {{"type": "user_message", "message": {user}}}}}
{{"type": "event_msg", "payload": {{"type": "agent_message", "message": {reply}}}}}
"#,
                        ),
                    )?;
                    use std::fmt::Write;
                    writeln!(
                        index,
                        r#"{{"id": "{id}", "thread_name": {title}, "updated_at": "{timestamp}"}}"#
                    )?;
                }
            }
        }
        fs::write(root.join("codex/session_index.jsonl"), index)?;
        let pin = json_string(&chat)?;
        fs::write(
            root.join("data/sheepdg/state.json"),
            format!(r#"{{"pinned_folders": [{pin}]}}"#),
        )?;

        let peer = env::current_exe()?.with_file_name("fixture-peer");
        ensure!(
            peer.is_file(),
            "build the fixture-peer example before generating screenshots"
        );
        symlink(peer, root.join("bin/fixture-peer"))?;
        write_executable(
            &root.join("bin/hc"),
            &format!(
                r#"#!/bin/sh
terminal='{{"address":"t1","state":"live","name":"{RUNNING_SESSION_ID}","labels":{{"sheepdg":"1","agent":"codex","session_id":"{RUNNING_SESSION_ID}"}}}}'
case "$1" in
    connect) exec "$HOME/../bin/fixture-peer" connect "$HOME/../stream.json" ;;
    ls) printf '{{"terminals":[%s]}}\n' "$terminal" ;;
    get) printf '%s\n' "$terminal" ;;
    *) exit 2 ;;
esac
"#,
            ),
        )?;
        // Only fake hc and its peer are on the app's PATH.
        write_executable(
            &root.join(".sheepdg-vhs-launch"),
            r#"#!/bin/bash
set -eu
root=${0%/*}
cd -- "$root"
root=$PWD
exec /usr/bin/env -i HOME="$root/home" PATH="$root/bin" TERM=xterm-256color \
    LANG=C.UTF-8 TZ=Asia/Taipei TMPDIR="$root/tmp" CLAUDE_CONFIG_DIR="$root/claude" CODEX_HOME="$root/codex" \
    XDG_CONFIG_HOME="$root/config" XDG_DATA_HOME="$root/data" XDG_CACHE_HOME="$root/cache" \
    XDG_STATE_HOME="$root/state" XDG_RUNTIME_DIR="$root/runtime" "$root/sheepdg"
"#,
        )
    }

    pub fn run() -> Result<()> {
        let mut args = env::args_os().skip(1);
        let root = args.next().context("missing fixture directory")?;
        let language = args.next().context("missing screenshot language")?;
        ensure!(
            args.next().is_none(),
            "expected a fixture directory and language"
        );
        ensure!(
            language == "en" || language == "zh-TW",
            "Unsupported screenshot language: {}",
            language.to_string_lossy()
        );
        seed(Path::new(&root), language.to_str().unwrap())
    }
}

fn main() -> std::process::ExitCode {
    #[cfg(unix)]
    let result = unix::run();
    #[cfg(not(unix))]
    let result = Err("the screenshot fixture requires Unix".into());
    support::exit(result)
}
