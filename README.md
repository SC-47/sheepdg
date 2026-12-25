<p align="center"><img src="docs/icon/sheepdg.svg" alt="sheepdg" width="128"></p>

[繁體中文](README.zh-TW.md)

# sheepdg

**A TUI for coding agent conversations.**

Browse and manage Claude Code and Codex conversations, each running in a [herdr](https://herdr.dev) terminal. sheepdg groups both agents' conversations by folder and supports English and Traditional Chinese. Running conversations appear first and carry a ●. Each folder shows up to five conversations, with the rest under **More…**. Forks, subagents, and other conversations started by another one are nested under it.

![Desktop conversation list with a running session and message preview](docs/screenshots/en/main-list.png)

## Continue conversations on your phone

sheepdg runs every conversation in a herdr-core (`hc`) terminal so you can pick up the same live Claude Code or Codex session remotely in the Herdr iOS or Android app over Tailscale ([mobile setup](https://herdr.dev/mobile/)). On your computer, use sheepdg; your phone does not need sheepdg. `hc` is required even if you never use a phone, because sheepdg starts and embeds every conversation through it.

1. Install `hc` and sheepdg on your computer.
2. Put your phone and computer on the same tailnet, with SSH or Tailscale SSH enabled.
3. Add the computer in the Herdr app, then tap the conversation's terminal to continue.

## Requirements

- herdr-core (`hc`)
- Claude Code (`claude`) and Codex (`codex`) on the path used by Herdr. Codex cleanup requires a CLI that supports `codex delete --force`.
- Rust and Cargo to build from source

## Install

1. Install [herdr-core (`hc`)](https://github.com/herdrdev/herdr-core) first. sheepdg exits with `Could not run hc ls` without it.

   ```sh
   curl -fsSL https://releases.herdr.dev/core/install.sh | sh
   hc --version
   ```

2. Install sheepdg. Release builds cover Apple Silicon macOS and aarch64 Linux; on other platforms, build from source.

   **macOS (Apple Silicon) and Linux (aarch64)**

   ```sh
   curl --proto '=https' --tlsv1.2 -LsSf https://github.com/SC-47/sheepdg/releases/latest/download/sheepdg-installer.sh | sh
   ```

To build and install from source, run this from the repository root.

```sh
cargo install --path . --locked
```

Both put `sheepdg` in `~/.cargo/bin`. If `which sheepdg` still shows an older copy elsewhere on your `PATH` (such as `~/.local/bin`), remove that copy or replace it with the new one.

### Omarchy shortcut

In `~/.config/hypr/bindings.lua`, use this binding to open sheepdg on **Super+Shift+A** or focus its existing terminal window. Adjust the binary path if you installed it elsewhere.

```lua
o.rebind("SUPER + SHIFT + A", "sheepdg", {
  tui = os.getenv("HOME") .. "/.cargo/bin/sheepdg",
  focus = true,
})
```

### Hourly cleanup timer

The service uses `~/.local/bin/sheepdg`. Check what cleanup would do with `sheepdg cleanup --dry-run` before enabling the timer.

```sh
cargo build --release --locked
install -Dm755 target/release/sheepdg "$HOME/.local/bin/sheepdg"
install -Dm644 contrib/systemd/sheepdg-cleanup.service "${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/sheepdg-cleanup.service"
install -Dm644 contrib/systemd/sheepdg-cleanup.timer "${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/sheepdg-cleanup.timer"
systemctl --user daemon-reload
systemctl --user enable --now sheepdg-cleanup.timer
```

If you use custom agent or XDG paths, make those environment variables available to the user service too.

## Usage

sheepdg shows two panes. The conversation list is on the left. The right pane previews the selected conversation: a running one shows its live terminal, read-only, and any other shows its messages. Opening a conversation, or clicking the live terminal, connects it in the right pane, and your keys, paste and mouse then go to Claude Code or Codex. Press F12 or click the list to return to the list. The conversation keeps running in hc when you pick another one. Drag the divider, or press `<` and `>`, to resize the panes. sheepdg remembers the width.

### Keys

| Key | Action |
| --- | --- |
| ↑ or `k`, ↓ or `j` | Move up or down in a list or scroll the full-width preview. |
| `gg` / `G` | Jump to the first or last row, or to the top or bottom of the full-width preview. In the main list, `s` also completes a pending `g`. Other keys cancel it. |
| Ctrl+D / Ctrl+U | Move down or up half a page in a list or scroll half a page in the full-width preview. |
| Enter | Open the selected conversation, show the folder or shell menu, expand or collapse **More…**, or open Manage when the list is empty. |
| Space | Open the selected row's menu or expand or collapse **More…**. |
| → or `l` / ← or `h` | Expand the selected conversation's children and step into them / collapse them or go back to the parent. |
| `o` | Open the selected conversation or focus the selected shell terminal. |
| `c` | Open the new-conversation menu from a folder or conversation row. |
| `p` | Open the selected conversation's full-width preview. |
| Ctrl+E or `]`, Ctrl+Y or `[` | Scroll the preview down or up one line. |
| `/` | Search titles and folder paths. Type or paste a query. Backspace removes its last character. Enter keeps the filter and returns to navigation. Esc clears it. |
| `n` / `N` | Jump to the next or previous visible search match and wrap at either end. With no active search, show a hint. |
| `f` | Toggle full-text search from the main list. It also searches user and assistant messages, tool calls and results, and thinking blocks for an exact phrase, ignoring case. The preview shows a matching excerpt. |
| Ctrl+R | Toggle case-insensitive regular expressions for the current search scope. |
| Ctrl+G | Search by describing a conversation. Enter starts the search. Esc cancels it or returns to the list. |
| Ctrl+L | Switch between English and Traditional Chinese from the main list and save the choice. |
| `r` | Reload the list, including in Schedules, Trash, and Hidden Folders. |
| `gs` | Open Schedules from the main list. |
| `gu` | Open Usage limits from the main list. |
| `g,` | Open the keyboard shortcut settings from the main list. |
| `m` | Open Manage. |
| `0` or Esc | Cancel a numbered menu or return from Schedules, Trash, Hidden Folders, or the full-width preview. Enter and `p` also close the full-width preview. Esc clears the search on the main list. |
| F12 | Return focus to the list from the connected terminal or the preview. |
| `<` and `>` | Narrow or widen the list pane. |
| `?` | Open keyboard help. Scroll with ↑/↓ or Ctrl+D/Ctrl+U. Press Esc, `q`, or `?` to close. |
| `q` | Quit outside help and text entry. |

In Rename and in the folder browser's path prompt, type or paste text. Use ←/→ or Home/End to move the cursor, and Backspace/Delete to edit. Enter saves and Esc cancels. An empty rename restores the original title.

`▸3` marks a conversation with three collapsed children. A child is listed under its parent even if it worked in another folder, and a search opens the parents of every match. Claude Code subagents are preview only because they cannot be resumed. A background conversation whose transcript does not name its parent stays at the top level.

Full-text and regex matching run locally without requiring ripgrep. Description search uses `claude -p` to suggest several phrases, searches Claude Code and Codex history locally, and sends the shortlisted titles and excerpts to Claude for ranking. It shows up to five conversations, with a reason in each preview. Hidden folders, Trash, and incognito are excluded.

### Numbered menus

Open a row's menu and press the number for the action.

| Menu | Choices |
| --- | --- |
| Conversation | **1** Open or resume · **2** Rename · **3** Move to Trash · **4** Preview · **5** Manage |
| Shell | **1** Focus terminal · **2** Close terminal after confirmation |
| Folder | **1** New conversation · **2** Pin or unpin · **3** Hide · **4** Manage |
| New conversation | **1** Claude · **2** Codex · **3** Incognito Claude · **4** Incognito Codex · **5** Bash |
| Manage | **1** Browse for a folder to add · **2** Hidden Folders · **3** Trash |

The folder browser starts in the selected row's folder, or in your home directory if that folder is unavailable. It lists subdirectories and hides dot directories by default.

| Keys | Folder browser |
| --- | --- |
| `j`/`k` or ↑/↓ | Move the highlight. |
| `l`, →, or Enter | Open the highlighted folder. |
| `h`, ←, or Backspace | Go to the parent folder. |
| `gg` / `G`, Ctrl-D/Ctrl-U | Jump to the top/bottom or move down/up by half a page. Any other key cancels a pending `g`. |
| `/`, Enter | Open a search prompt at the bottom. Type part of a folder name and press Enter to jump forward to the first case-insensitive match, wrapping at the end. All entries stay visible. |
| `n` / `N` | Jump to the next/previous match, wrapping in either direction. The pattern is kept when you change folders. |
| Esc | Cancel the search prompt or close the browser. |
| `.`, `~` | Toggle dot directories or jump home. |
| Space or `a`, `A` | Add the highlighted folder with Space or `a`. Add the current folder with `A`. |
| `p` or `:` | Edit a path prefilled with the current folder and a trailing separator. |
| Trash | Select a row and press Enter. **1** Restore · **2** Permanently delete |
| Confirmation | **1** Confirm · **0** Cancel |

Pinned folders (◆) appear first, in the order you pinned them. Nothing is pinned by default. sheepdg remembers folders you add or use. In Hidden Folders, press Enter on a folder to unhide it.

Live bash, zsh, fish, and sh terminals from Herdr appear with ● under their working folders. Select a shell to watch it, then click its pane or press `o` to focus it. Title and folder search matches shell titles, names, and paths. Full-text and description search cover conversations only.

Incognito options require the `claude-incognito` and `codex-incognito` commands on Herdr's path. They always launch in the `incognito` folder under sheepdg's state directory, which sheepdg creates when needed. sheepdg hides that folder, its subfolders, and their conversations and shells from the main list and search. The wrappers control what the agents record.

## Schedules

Press `gu` from the main list to see how much of each Claude and Codex subscription limit is left, and when it resets. A model with its own limit, such as Fable, is listed separately. Press Enter or Space to switch between what is left and what is used. sheepdg remembers the choice. The numbers come from `claude -p /usage` and `codex app-server`, which use the accounts those commands are signed in to and send no model requests.

When Codex has a reset available, press `1` or click **Use a reset** to review how much of each limit is used before confirming. Using a reset cannot be undone. If sheepdg cannot confirm the result, retrying from the page will not use a second reset. When Claude's limits are available, press `2` or click its reset option to confirm opening `/limit-reset` in the right pane. Depending on your plan, Claude Code may use a reset right away.

Press `g,` from the main list, or choose **Keyboard shortcuts** in Manage, to change any shortcut. Select one, press Enter, and press the new key, or two keys in a row for a sequence such as `gs`. If the key is already used, sheepdg names the other shortcut and waits for you to pick another key or move it. Press `R` to restore every default. Changes are stored under `[keys]` in `config.toml`. Enter, Esc, the number keys, and text-editing keys are fixed. The keys in this README are the defaults.

**Stay awake while agents work** in Manage keeps the computer from sleeping while any agent in the terminal list is working. It is off by default, and works only while sheepdg is open. On Linux it uses `systemd-inhibit`, on macOS `caffeinate`. In Try Omarchy on a Mac it also turns on Omarchy's Stay Awake, which keeps the Mac awake. The screen then does not lock by itself. sheepdg turns it off when the work ends, unless you turned it on yourself. It cannot prevent sleep when you close the Mac's lid.

**Close idle conversations** in Manage ends every sheepdg terminal whose agent has finished its turn, except the one shown on the right. This frees their memory and stops their background commands. The conversations stay in the list and can be resumed.

Schedules also lists your own systemd timers from `~/.config/systemd/user`, with their last result. Their menu can pause or enable the timer, run it now, change its time, or show its latest log. A new time is stored in a drop-in (`<name>.timer.d/sheepdg.conf`), so your unit files stay as they are. A timer with `Persistent=true` runs at once if enabling it or changing its time shows that a run was missed.

Press `gs` from the main list to see Claude and Codex schedules. The view shows each task's rule, status, last run, next run when available, and working folders. Select a row and press Enter or Space to open its menu. Press `1` in the menu to pause or enable the schedule, or `2` to open the deletion prompt. Press `dd` on a row to open the same prompt directly, then press `1` to confirm. Press `r` to refresh or Esc to go back.

Claude schedules come from the `claude-code-sessions` and `local-agent-mode-sessions` directories under the Claude desktop config (`~/.config/Claude` on Linux or `~/Library/Application Support/Claude` on macOS). Codex automations come from `sqlite/codex.db` under `CODEX_HOME` (default `~/.codex`). Deleting a schedule keeps the Claude prompt files or Codex run history. Changes may require restarting the corresponding app.

## Config and data

- Settings are stored in `config.toml`. Renames, folder preferences, and Trash are stored in `state.json`.
- On Linux, config is under `$XDG_CONFIG_HOME/sheepdg` (default `~/.config/sheepdg`) and state is under `$XDG_DATA_HOME/sheepdg` (default `~/.local/share/sheepdg`).
- Both files are under `~/Library/Application Support/sheepdg` on macOS.
- Claude Code transcripts and input history come from `projects/` and `history.jsonl` under `~/.claude`. Override this root with `CLAUDE_CONFIG_DIR`.
- Codex reads thread metadata from the latest `state_*.sqlite` and from `session_index.jsonl`. It reads transcripts from `sessions/`, `archived_sessions/`, and the paths listed in the database. The default root is `~/.codex`. Override it with `CODEX_HOME`.

Press Ctrl+L in the main list to switch immediately between English and Traditional Chinese and save your choice to `config.toml`. You can also set the top-level `language` to `"en"` for English (the default) or `"zh-TW"` for Traditional Chinese. Manual edits take effect the next time you run sheepdg. This setting also applies to command-line help and cleanup output.

These are the defaults:

```toml
language = "en"

[cleanup]
idle_hours = 24
trash_days = 30
codex_days = 30
```

## Trash and cleanup

Trash shows deletion dates in your local time zone. Moving a conversation to Trash requires confirmation. For a running conversation, confirmation first closes its matched Herdr terminals. The agent records stay on disk. Restore returns the conversation to the catalog. You can also permanently delete it from Trash after confirming.

Closing a shell from its menu ends the terminal immediately after confirmation. Trash holds conversations only, and cleanup leaves unlabelled shells alone.

Permanent deletion removes the Trash entry and any sheepdg rename after the agent records are deleted.

- **Claude Code.** sheepdg removes the session's `<id>.jsonl` transcript and its matching `<id>/` directory under `projects/*/`. It removes lines whose `sessionId` matches from Claude's `history.jsonl`.
- **Codex.** sheepdg runs `codex delete --force <id>` with the configured `CODEX_HOME`. The Codex CLI handles removal of the session records.

The timer runs `sheepdg cleanup` hourly. Use `sheepdg cleanup --dry-run` to list the actions without applying them. By default, cleanup:

- Closes live Herdr terminals with a `sheepdg` label that have reported `idle` or `done` for over 24 hours. This step keeps their conversation records for resuming later.
- Permanently deletes conversations that have been in Trash for over 30 days.
- Permanently deletes other Codex conversations last updated over 30 days ago. Claude Code's own `cleanupPeriodDays` setting governs age-based retention for Claude conversations outside Trash.

Cleanup skips permanent deletion while sheepdg still sees a matching live terminal.

## Development

### Checks before pushing

CI tests on Linux only; the macOS release binary is cross-compiled on Linux (`scripts/dist-build-macos.sh`), and macOS tests run weekly in `.github/workflows/macos.yml`. On a Mac, link the pre-push hook so each push runs formatting, Clippy, and the tests first:

```sh
ln -s ../../scripts/pre-push .git/hooks/pre-push
```

### Regenerate third-party license notices

Run these commands from the repository root after updating dependencies.

```sh
cargo install cargo-about --version 0.9.3 --locked --features cli
cargo about generate --locked --fail about.hbs --output-file THIRD-PARTY-LICENSES
```

### Regenerate screenshots

Install VHS, ttyd, FFmpeg, a Chromium-based browser supported by VHS, Rust, and the Maple Mono NF CN font. From the repository root, run:

```sh
scripts/screenshots.sh
```

The script builds sheepdg and runs the tapes in `docs/tapes/` with invented conversations, an isolated home, and a fake `hc`. It writes the English PNGs to `docs/screenshots/en/` and the Traditional Chinese PNGs to `docs/screenshots/zh-TW/`.

## Acknowledgements

- [Herdr](https://herdr.dev) and [herdr-core](https://github.com/herdrdev/herdr-core) provide the terminal sessions that sheepdg launches and embeds.
- [Claude Code](https://github.com/anthropics/claude-code) and [OpenAI Codex CLI](https://github.com/openai/codex) are the coding agents whose conversations sheepdg manages.
- [Ratatui](https://github.com/ratatui/ratatui) renders the terminal interface.

License notices for the other Rust crates are in [THIRD-PARTY-LICENSES](THIRD-PARTY-LICENSES).

sheepdg is an independent project with no affiliation with Herdr, Anthropic, or OpenAI. All trademarks belong to their respective owners.
