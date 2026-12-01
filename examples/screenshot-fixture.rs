//! Create invented transcripts for the screenshot tapes.
mod support;

#[cfg(unix)]
mod unix {
    use std::{
        env, fs,
        os::unix::fs::{symlink, DirBuilderExt, PermissionsExt},
        path::Path,
    };

    use chrono::NaiveDate;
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
        Atlas,
        Journal,
    }

    type Transcript = (&'static str, &'static str, &'static str);

    const SESSIONS: &[Session] = &[
    Session {
        agent: Agent::Claude,
        id: "trail-notes",
        project: Project::Chat,
        en: (
            "Trail survey",
            "Turn this week's trail notes into a short presentation.",
            "I grouped the observations by trail conditions, signs, and water stops. I flagged the gravel stretches that get slippery after rain.",
        ),
        zh: (
            "整理步道調查筆記",
            "把這週的步道記錄整理成一份簡報。",
            "我把觀察分成路況、指標和補水點。雨後的碎石路段另外標了提醒。",
        ),
    },
    Session {
        agent: Agent::Codex,
        id: "map-key",
        project: Project::Chat,
        en: (
            "GPX map legend",
            "Group the map symbols by what a walker needs to know.",
            "I grouped the symbols into directions, facilities, and trail conditions.",
        ),
        zh: (
            "調整 GPX 地圖圖例",
            "依照步行者需要的資訊整理地圖符號。",
            "已把符號分成方向、設施與路況三類。",
        ),
    },
    Session {
        agent: Agent::Claude,
        id: "checklist",
        project: Project::Chat,
        en: (
            "Overnight gear list",
            "Make a packing list for a two-day hike.",
            "I listed shared gear first, then added layers and rain gear for the forecast.",
        ),
        zh: (
            "出發前的裝備清單",
            "幫我整理一份兩天一夜的裝備清單。",
            "先列共用裝備，再按天氣補上雨具和保暖層。",
        ),
    },
    Session {
        agent: Agent::Codex,
        id: "check-links",
        project: Project::Chat,
        en: (
            "Check guide links",
            "Can we check whether the trail guide still links to the right pages?",
            "Three links now redirect. I updated the guide and checked the replacements.",
        ),
        zh: (
            "檢查步道指南的連結",
            "幫我確認步道指南的連結是否還能使用。",
            "有三個連結已重新導向。我更新了指南，並確認新連結可用。",
        ),
    },
    Session {
        agent: Agent::Claude,
        id: "photo-notes",
        project: Project::Chat,
        en: (
            "Trail photo captions",
            "Write short captions for the valley trail photos.",
            "I added the location and time to each photo so readers can follow the route.",
        ),
        zh: (
            "補上照片說明",
            "替溪谷步道的照片寫幾句簡短的說明。",
            "每張照片都補上位置和拍攝時間，方便沿著路線瀏覽。",
        ),
    },
    Session {
        agent: Agent::Codex,
        id: "import-csv",
        project: Project::Chat,
        en: (
            "Import GPX waypoints",
            "Add a small CSV import for the waypoint log.",
            "The importer reports each row with missing coordinates before saving.",
        ),
        zh: (
            "從 CSV 匯入 GPX 航點",
            "幫航點紀錄加上簡單的 CSV 匯入功能。",
            "匯入工具會在儲存前列出缺少座標的每一列。",
        ),
    },
    Session {
        agent: Agent::Claude,
        id: "outline",
        project: Project::Chat,
        en: (
            "Plan a spring hike",
            "Compare two routes for a spring hike.",
            "The riverside route is shorter. The ridge route has an extra viewpoint.",
        ),
        zh: (
            "規劃春季路線",
            "比較兩條適合春天走的路線。",
            "河岸路線較短，稜線路線則可以多安排一個觀景點。",
        ),
    },
    Session {
        agent: Agent::Codex,
        id: "offline-maps",
        project: Project::Atlas,
        en: (
            "Cache offline maps",
            "Keep the trail map usable without a network connection.",
            "The cache stores tiles in WGS84 and evicts the least recently used tiles.",
        ),
        zh: (
            "快取離線地圖圖磚",
            "讓步道地圖在沒有網路時也能使用。",
            "快取會儲存 WGS84 圖磚，並淘汰最久未使用的項目。",
        ),
    },
    Session {
        agent: Agent::Claude,
        id: "rain-log",
        project: Project::Journal,
        en: (
            "Rainfall summary",
            "Make a table of rainfall at the three stations.",
            "I converted the readings to millimeters and marked the two missing dates.",
        ),
        zh: (
            "彙整雨量觀測",
            "把三個觀測點的雨量整理成表格。",
            "已統一成毫米，並把兩筆漏記的日期標出來。",
        ),
    },
    Session {
        agent: Agent::Claude,
        id: "old-draft",
        project: Project::Chat,
        en: (
            "Route draft",
            "Put together the first itinerary.",
            "I drafted the travel times and route.",
        ),
        zh: (
            "舊行程草稿",
            "整理第一版行程。",
            "先把交通時間和路線列成草稿。",
        ),
    },
    Session {
        agent: Agent::Codex,
        id: "old-index",
        project: Project::Atlas,
        en: (
            "Old tile list",
            "List the map tiles in the first export.",
            "The draft index lists the tiles in coordinate order.",
        ),
        zh: (
            "舊圖磚索引",
            "列出第一次匯出的地圖圖磚。",
            "索引草稿依照座標順序列出圖磚。",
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

    fn trash_ms(day: u32) -> i64 {
        NaiveDate::from_ymd_opt(2026, 11, day)
            .unwrap()
            .and_hms_opt(0, 0, 0)
            .unwrap()
            .and_utc()
            .timestamp_millis()
    }

    fn seed(root: &Path, language: &str) -> Result<()> {
        let english = language == "en";
        let projects = root.join("home/Projects");
        let chat = projects.join("chat");
        let atlas = projects.join("atlas");
        let journal = projects.join(if english {
            "field-notes"
        } else {
            "田野筆記"
        });
        for folder in [
            chat.join("incognito"),
            atlas.clone(),
            journal.clone(),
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
                Project::Atlas => &atlas,
                Project::Journal => &journal,
            };
            let timestamp = format!("2026-11-{:02}T09:00:00Z", 28 - position);
            let id = session.id;
            let cwd = json_string(folder)?;
            let title = json_string(title)?;
            let user = json_string(user)?;
            let reply = json_string(reply)?;
            if position == 0 {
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
        let claude = trash_ms(27);
        let codex = trash_ms(26);
        fs::write(
            root.join("data/sheepdg/state.json"),
            format!(
                r#"{{"pinned_folders": [{pin}], "trash": {{"claude": {{"old-draft": {claude}}}, "codex": {{"old-index": {codex}}}}}}}"#,
            ),
        )?;

        let peer = env::current_exe()?.with_file_name("fixture-peer");
        ensure!(
            peer.is_file(),
            "build the fixture-peer example before generating screenshots"
        );
        symlink(peer, root.join("bin/fixture-peer"))?;
        write_executable(
            &root.join("bin/hc"),
            r#"#!/bin/sh
case "$1" in
    connect) exec "$HOME/../bin/fixture-peer" connect "$HOME/../stream.json" ;;
    ls) echo '{"terminals":[{"address":"t1","state":"live"}]}' ;;
    get) echo '{"address":"t1","state":"live","name":"trail-notes","labels":{"sheepdg":"1","agent":"claude","session_id":"trail-notes"}}' ;;
    *) exit 2 ;;
esac
"#,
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
