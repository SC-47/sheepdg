"""Create invented transcripts using the formats exercised in tests/launch.rs."""

import json
import sys
from datetime import date
from pathlib import Path


def write_jsonl(path, rows):
    path.write_text(
        "".join(json.dumps(row, ensure_ascii=False) + "\n" for row in rows),
        encoding="utf-8",
    )


def write_executable(path, script):
    path.write_text(script, encoding="utf-8")
    path.chmod(0o700)


def seed(root, language):
    def localized(english, traditional_chinese):
        return english if language == "en" else traditional_chinese

    home = root / "home"
    chat = home / "Projects/chat"
    atlas = home / "Projects/atlas"
    journal = home / "Projects" / localized("field-notes", "田野筆記")
    for folder in (
        chat / "incognito", atlas, journal, root / "claude/projects/demo",
        root / "codex/sessions", root / "data/sheepdg", root / "config",
        root / "cache", root / "state", root / "runtime", root / "tmp", root / "bin",
    ):
        folder.mkdir(parents=True, mode=0o700)

    (root / "config/sheepdg").mkdir()
    (root / "config/sheepdg/config.toml").write_text(
        f'language = "{language}"\n', encoding="utf-8"
    )

    sessions = [
        ("claude", "trail-notes", chat, localized(
            ("Trail survey",
             "Turn this week's trail notes into a short presentation.",
             "I grouped the observations by trail conditions, signs, and water stops. "
             "I flagged the gravel stretches that get slippery after rain."),
            ("整理步道調查筆記",
             "把這週的步道記錄整理成一份簡報。",
             "我把觀察分成路況、指標和補水點。雨後的碎石路段另外標了提醒。"),
        )),
        ("codex", "map-key", chat, localized(
            ("GPX map legend",
             "Group the map symbols by what a walker needs to know.",
             "I grouped the symbols into directions, facilities, and trail conditions."),
            ("調整 GPX 地圖圖例",
             "依照步行者需要的資訊整理地圖符號。",
             "已把符號分成方向、設施與路況三類。"),
        )),
        ("claude", "checklist", chat, localized(
            ("Overnight gear list",
             "Make a packing list for a two-day hike.",
             "I listed shared gear first, then added layers and rain gear for the forecast."),
            ("出發前的裝備清單",
             "幫我整理一份兩天一夜的裝備清單。",
             "先列共用裝備，再按天氣補上雨具和保暖層。"),
        )),
        ("codex", "check-links", chat, localized(
            ("Check guide links",
             "Can we check whether the trail guide still links to the right pages?",
             "Three links now redirect. I updated the guide and checked the replacements."),
            ("檢查步道指南的連結",
             "幫我確認步道指南的連結是否還能使用。",
             "有三個連結已重新導向。我更新了指南，並確認新連結可用。"),
        )),
        ("claude", "photo-notes", chat, localized(
            ("Trail photo captions",
             "Write short captions for the valley trail photos.",
             "I added the location and time to each photo so readers can follow the route."),
            ("補上照片說明",
             "替溪谷步道的照片寫幾句簡短的說明。",
             "每張照片都補上位置和拍攝時間，方便沿著路線瀏覽。"),
        )),
        ("codex", "import-csv", chat, localized(
            ("Import GPX waypoints",
             "Add a small CSV import for the waypoint log.",
             "The importer reports each row with missing coordinates before saving."),
            ("從 CSV 匯入 GPX 航點",
             "幫航點紀錄加上簡單的 CSV 匯入功能。",
             "匯入工具會在儲存前列出缺少座標的每一列。"),
        )),
        ("claude", "outline", chat, localized(
            ("Plan a spring hike",
             "Compare two routes for a spring hike.",
             "The riverside route is shorter. The ridge route has an extra viewpoint."),
            ("規劃春季路線",
             "比較兩條適合春天走的路線。",
             "河岸路線較短，稜線路線則可以多安排一個觀景點。"),
        )),
        ("codex", "offline-maps", atlas, localized(
            ("Cache offline maps",
             "Keep the trail map usable without a network connection.",
             "The cache stores tiles in WGS84 and evicts the least recently used tiles."),
            ("快取離線地圖圖磚",
             "讓步道地圖在沒有網路時也能使用。",
             "快取會儲存 WGS84 圖磚，並淘汰最久未使用的項目。"),
        )),
        ("claude", "rain-log", journal, localized(
            ("Rainfall summary",
             "Make a table of rainfall at the three stations.",
             "I converted the readings to millimeters and marked the two missing dates."),
            ("彙整雨量觀測",
             "把三個觀測點的雨量整理成表格。",
             "已統一成毫米，並把兩筆漏記的日期標出來。"),
        )),
        ("claude", "old-draft", chat, localized(
            ("Route draft",
             "Put together the first itinerary.",
             "I drafted the travel times and route."),
            ("舊行程草稿",
             "整理第一版行程。",
             "先把交通時間和路線列成草稿。"),
        )),
        ("codex", "old-index", atlas, localized(
            ("Old tile list",
             "List the map tiles in the first export.",
             "The draft index lists the tiles in coordinate order."),
            ("舊圖磚索引",
             "列出第一次匯出的地圖圖磚。",
             "索引草稿依照座標順序列出圖磚。"),
        )),
    ]
    _, user, reply = sessions[0][3]
    (root / "stream.json").write_text(
        json.dumps([language, user, reply], ensure_ascii=False), encoding="utf-8"
    )
    index = []
    for position, (agent, session, folder, (title, user, reply)) in enumerate(sessions):
        timestamp = f"2026-11-{28 - position:02}T09:00:00Z"
        if agent == "claude":
            rows = [
                {"type": "ai-title", "sessionId": session, "aiTitle": title},
                {"type": "user", "sessionId": session, "cwd": str(folder),
                 "entrypoint": "cli", "timestamp": timestamp, "message": {"content": user}},
                {"type": "assistant", "sessionId": session, "message": {"content": reply}},
            ]
            write_jsonl(root / f"claude/projects/demo/{session}.jsonl", rows)
        else:
            rows = [
                {"type": "session_meta", "payload": {
                    "id": session, "cwd": str(folder), "timestamp": timestamp, "source": "cli",
                }},
                {"type": "event_msg", "payload": {"type": "user_message", "message": user}},
                {"type": "event_msg", "payload": {"type": "agent_message", "message": reply}},
            ]
            write_jsonl(root / f"codex/sessions/rollout-{session}.jsonl", rows)
            index.append({"id": session, "thread_name": title, "updated_at": timestamp})
    write_jsonl(root / "codex/session_index.jsonl", index)
    epoch = date(1970, 1, 1)
    (root / "data/sheepdg/state.json").write_text(json.dumps({
        "pinned_folders": [str(chat)],
        "trash": {
            "claude": {"old-draft": (date(2026, 11, 27) - epoch).days * 86_400_000},
            "codex": {"old-index": (date(2026, 11, 26) - epoch).days * 86_400_000},
        },
    }), encoding="utf-8")

    (root / "bin/python3").symlink_to(sys.executable)
    (root / "bin/fixture-stream.py").write_bytes(
        Path(__file__).with_name("fixture-stream.py").read_bytes()
    )
    # The same ls/get JSON protocol as the fake in tests/launch.rs.
    write_executable(root / "bin/hc", """#!/bin/sh
case "$1" in
    connect) exec python3 -I "$HOME/../bin/fixture-stream.py" "$HOME/../stream.json" ;;
    ls) echo '{"terminals":[{"address":"t1","state":"live"}]}' ;;
    get) echo '{"address":"t1","state":"live","name":"trail-notes","labels":{"sheepdg":"1","agent":"claude","session_id":"trail-notes"}}' ;;
    *) exit 2 ;;
esac
""")
    # Only fake hc is on the app's PATH. Tapes can launch it only from this fixture.
    write_executable(root / ".sheepdg-vhs-launch", """#!/bin/bash
set -eu
root=${0%/*}
cd -- "$root"
root=$PWD
exec /usr/bin/env -i HOME="$root/home" PATH="$root/bin" TERM=xterm-256color \\
    LANG=C.UTF-8 TZ=Asia/Taipei TMPDIR="$root/tmp" CLAUDE_CONFIG_DIR="$root/claude" CODEX_HOME="$root/codex" \\
    XDG_CONFIG_HOME="$root/config" XDG_DATA_HOME="$root/data" XDG_CACHE_HOME="$root/cache" \\
    XDG_STATE_HOME="$root/state" XDG_RUNTIME_DIR="$root/runtime" "$root/sheepdg"
""")


if __name__ == "__main__":
    root, language = sys.argv[1:]
    if language not in ("en", "zh-TW"):
        sys.exit(f"Unsupported screenshot language: {language}")
    seed(Path(root), language)
