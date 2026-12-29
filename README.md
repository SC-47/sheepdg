<p align="center"><img src="docs/icon/sheepdg.svg" alt="sheepdg" width="128"></p>

[繁體中文](README.zh-TW.md)

# sheepdg

**A TUI for coding agent conversations.**

Browse and manage the conversations of Claude Code, Codex and [many other agents](#other-agents), each running in a [herdr](https://herdr.dev) terminal. sheepdg groups them by folder and supports English and Traditional Chinese. Running conversations appear first and carry a ●. Each folder shows up to five conversations, with the rest under **More…**. Forks, subagents, and other conversations started by another one are nested under it.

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

sheepdg shows two panes. The conversation list is on the left. The right pane shows the selected conversation: a running one shows its live terminal at once, and any other shows its messages. Keys stay with the list until you open the conversation or click its terminal. Your keys, paste and mouse then go to the agent. Press F12 or click the list to return to the list. The conversation keeps running in hc when you pick another one. Drag the divider, or press `<` and `>`, to resize the panes. sheepdg remembers the width. Watching never changes the terminal's size; when the terminal and the pane differ in size, the Watching title shows the terminal's size and explains that it follows the device using it. Opening the conversation fits the terminal to the pane.

### Keys

| Key | Action |
| --- | --- |
| ↑ or `k`, ↓ or `j` | Move up or down in a list. |
| `gg` / `G` | Jump to the first or last row. Any other key cancels a pending `g`. |
| Ctrl+D / Ctrl+U | Move down or up half a page in a list. |
| Enter | Open the selected conversation or shell terminal, show the group or folder menu, expand or collapse **More…**, or open Manage when the list is empty. |
| Space | Open the selected row's menu or expand or collapse **More…**. |
| → or `l` / ← or `h` | Expand or collapse a group or conversation tree. Step into an open group or tree, or go back to a parent conversation. |
| `c` | Open the new-conversation menu from a folder or conversation row. |
| Ctrl+E or `]`, Ctrl+Y or `[` | Scroll the preview down or up one line. |
| `/` | Search titles and folder paths. Type or paste a query. Backspace removes its last character. Enter keeps the filter and returns to navigation. Esc clears it. |
| `r` | Reload the list, including in Schedules, Trash, and Hidden Folders. |
| `gs` | Open Schedules from the main list. |
| `gu` | Open Usage limits from the main list. |
| `m` | Open Manage. |
| `0` or Esc | Cancel a numbered menu or go back from another page. Esc clears the search on the main list. |
| F12 | Return focus to the list from the connected terminal. |
| `<` and `>` | Narrow or widen the list pane. |
| `?` or `g,` | See every shortcut and change it. |
| `q` | Quit outside text entry. |

In Rename, New group, and the folder browser's path prompt, type or paste text. Use ←/→ or Home/End to move the cursor, and Backspace/Delete to edit. Enter saves and Esc cancels. Clearing a conversation title restores the original title. Group names must be nonempty and unique.

`▸3` marks a conversation with three collapsed children. A child is listed under its parent even if it worked in another folder, and a search opens the parents of every match. Select a Claude Code subagent to inspect it, or press Space to move it to Trash. Delegated run records also appear under their parent and can be previewed there.

A conversation preview starts with its five latest messages. Claude Code subagents and nested Codex conversations show their task above a timeline of assistant text and tool calls. Scroll up to load earlier pages and down to return to newer ones. The preview marks whether there is earlier content or you have reached the start. Changing rows discards the page.

The title and folder filter runs locally. Hidden folders, Trash, and incognito are excluded.

### Numbered menus

Open a row's menu and press the number for the action.

A row's menu contains actions on that row's object (group, folder, conversation, subagent, or terminal). Program wide actions are in Manage, opened with `m`.

| Menu | Choices |
| --- | --- |
| Conversation | **1** Open or resume · **2** Rename · **3** Move to Trash |
| Shell | **1** Focus terminal · **2** Close terminal after confirmation |
| Group | **1** Rename · **2** Dissolve group (confirmation required) |
| Folder | **1** New conversation · **2** Pin or unpin · **3** Hide · **4** Add to group… · **5** Remove from this group (inside a group) |
| New conversation | **1** Claude · **2** Codex · **3** Incognito Claude · **4** Incognito Codex · **5** Bash · **6** and later, other installed agents |
| Subagent actions | **1** Move to Trash |
| Manage | **1** Open a folder · **2** Hidden folders · **3** Trash · **4** Keyboard shortcuts · **5** Close idle conversations · **6** Settings |

The folder browser starts in the selected row's folder, or in your home directory if that folder is unavailable. It lists subdirectories and hides dot directories by default.

| Keys | Folder browser |
| --- | --- |
| `j`/`k` or ↑/↓ | Move the highlight. |
| `l`, →, or Enter | Open the highlighted folder. |
| `h`, ←, or Backspace | Go to the parent folder. |
| `gg` / `G`, Ctrl-D/Ctrl-U | Jump to the top/bottom or move down/up by half a page. Any other key cancels a pending `g`. |
| `/`, Enter | Open a search prompt at the bottom. Type part of a folder name and press Enter to jump forward to the first case-insensitive match, wrapping at the end. All entries stay visible. Press `/` and Enter again to jump to the next match. |
| Esc | Cancel the search prompt or close the browser. |
| `.`, `~` | Toggle dot directories or jump home. |
| Space or `a`, `A` | Use the highlighted folder with Space or `a`, or the current folder with `A`. This opens its folder menu. |
| `:` | Edit a path prefilled with the current folder and a trailing separator. |
| Trash | Select a row and press Enter. **1** Restore · **2** Permanently delete |
| Confirmation | **1** Confirm · **0** Cancel |

Groups collect folders from any path and appear in creation order above the ungrouped folders. A folder can appear in multiple groups. Use **Add to group…** on a folder to select an existing group or create one. Groups keep their folders in the order they were added, including folders without conversations. Empty groups stay in the list until you dissolve them. Dissolving a group leaves its folders and conversations intact. Folders with no remaining memberships follow the regular ungrouped list rules.

Groups remember whether they are collapsed. Searching temporarily opens groups with matching folders or conversations. Hidden folders are also hidden inside groups. In Hidden Folders, press Enter on a folder to unhide it.

Among ungrouped folders, pinned folders (◆) appear first in pin order. Nothing is pinned by default. An ungrouped folder without conversations or live terminals appears if pinned.

Live bash, zsh, fish, and sh terminals from Herdr appear with ● under their working folders. Select a shell to watch it, then click its pane or press Enter to focus it. The title and folder filter matches shell titles, names, and paths.

Incognito options require the `claude-incognito` and `codex-incognito` commands on Herdr's path. They always launch in the `incognito` folder under sheepdg's state directory, which sheepdg creates when needed. sheepdg hides that folder, its subfolders, and their conversations and shells from the main list and search. The wrappers control what the agents record.

## Other agents

An agent whose command is in your `PATH` when sheepdg starts appears in the **New conversation** menu after Bash. After the ninth option, press the letter shown.

| Support | Agents |
| --- | --- |
| List, preview and resume | CodeBuddy, Devin, Kilo Code, MiMo Code, OMP, OpenCode, OpenCode 2, Pi, Prime Agent, Qoder, Qoder CN, Qwen Code, ZCode |
| Start and watch | Aider, Amp, Ante, Antigravity, Auggie, Autohand, Cline, Codebuff, Command Code, Continue, Crush, Cursor, Droid, DSH, Freebuff, Gemini, GitHub Copilot, Goose, Grok, Hermes, Jcode, Kimi, Kiro, MiniMax Code, Mistral Vibe, Muse, OpenClaude, OpenClaw, Reasonix, Rovo Dev, Trae |

An agent of the second group is listed as a terminal while it runs. Its past conversations are not shown, so sheepdg does not close its terminal for being idle.

sheepdg only reads the records of these agents, in their default folders, and never deletes them. Moving a conversation to Trash hides it in sheepdg. If the records of an agent cannot be read, the last known ones stay in the list and a refresh shows the reason.

These agents are tested with sample files made from their source code or documentation, not with the agents themselves.

## Usage limits

The two hint lines at the bottom of the main list show usage for up to two agents, in the same order as the usage page by default. In Settings, **Usage corner line 1** and **Usage corner line 2** let you pick an agent or leave that line empty with **none**. Each window shows its percentage in an aligned field. By default, the percentage is bold and yellow with ` !` from 75% used, and bold and red with ` !!` from 90% used. Both thresholds are adjustable in Settings. When space is tight, a whole block is omitted if it does not fit beside the key hints. Only the agents selected for the corner refresh at startup and every five minutes. Press `gu` to refresh all agents on demand. The first frame shows saved percentages for windows whose reset time is still ahead, with dim dashes where a current value is unavailable. The corner stays visible during refreshes. Turn off **Show usage corner** in Settings to hide it and stop automatic reads.

Press `gu` from the main list to see how much of each Claude and Codex subscription limit is left, and when it resets. A model with its own limit, such as Fable, is listed separately. Press Enter or Space on the usage page or change **Usage shows** in Settings to switch between remaining and used. Both views share the saved choice and default to remaining. Both display modes apply warnings based on the percentage used. The numbers come from `claude -p /usage` and `codex app-server`, which use the accounts those commands are signed in to and send no model requests.

When Codex has a reset available, press `3` or click **Use a reset** to review how much of each limit is used before confirming. Using a reset cannot be undone. If sheepdg cannot confirm the result, retrying from the page will not use a second reset. When Claude's limits are available, press `2` or click its reset option to confirm opening `/limit-reset` in the right pane. Depending on your plan, Claude Code may use a reset right away.

## Changing shortcuts

Press `?` or `g,` from the main list, or choose **Keyboard shortcuts** in Manage, to change any shortcut. Select one, press Enter, and press the new key, or two keys in a row for a sequence such as `gs`. If the key is already used, sheepdg names the other shortcut and waits for you to pick another key or move it. Press `R` to restore every default. Changes are stored under `[keys]` in `config.toml`. Enter, Esc, the number keys, and text-editing keys are fixed. The keys in this README are the defaults.

## Running agents

**Stay awake while agents work** in Settings keeps the computer from sleeping while any agent in the terminal list is working. It is off by default, and works only while sheepdg is open. On Linux it uses `systemd-inhibit`, on macOS `caffeinate`. In Try Omarchy on a Mac it also turns on Omarchy's Stay Awake, which keeps the Mac awake. The screen then does not lock by itself. sheepdg turns it off when the work ends, unless you turned it on yourself. It cannot prevent sleep when you close the Mac's lid.

**Close idle conversations** in Manage ends every sheepdg terminal whose agent has finished its turn, except the one shown on the right. This frees their memory and stops their background commands. A conversation whose agent waits for a helper it started with `hc run` stays open. The conversations stay in the list and can be resumed. Incognito conversations are left open.

## Schedules

Press `gs` from the main list to see your schedules with their rule, status, last and next run, and working folder. Press Enter or Space on a row to open its menu, `r` to refresh, or Esc to go back.

Schedules lists your own systemd timers from `~/.config/systemd/user`, with their last result. Their menu can pause or enable the timer, run it now, change its time, or show its latest log. A new time is stored in a drop-in (`<name>.timer.d/zz-sheepdg.conf`), so your unit files stay as they are. A timer with `Persistent=true` runs at once if enabling it or changing its time shows that a run was missed.

## Config and data

- Settings are stored in `config.toml`. The usage mode, renames, folder preferences, groups, and Trash are stored in `state.json`.
- On Linux, config is under `$XDG_CONFIG_HOME/sheepdg` (default `~/.config/sheepdg`) and state is under `$XDG_DATA_HOME/sheepdg` (default `~/.local/share/sheepdg`).
- On macOS, config and data are under `~/Library/Application Support/sheepdg`.
- Claude Code transcripts come from `projects/` under `~/.claude`. Override this root with `CLAUDE_CONFIG_DIR`.
- Codex reads thread metadata from the latest `state_*.sqlite` and from `session_index.jsonl`. It reads transcripts from `sessions/`, `archived_sessions/`, and the paths listed in the database. The default root is `~/.codex`. Override it with `CODEX_HOME`.
- `PI_CODING_AGENT_DIR`, `PRIME_AGENT_CODING_AGENT_DIR`, `QWEN_HOME`, `CODEBUDDY_CONFIG_DIR`, `QODER_CONFIG_DIR`, and `QODERCN_CONFIG_DIR` move the folders of those agents.

Choose **6 Settings** in Manage to change the language, keep-awake behavior, usage corner visibility and line choices, usage mode, usage warning thresholds, and cleanup values. Select a row and press Enter to change it. Changes are saved immediately. The usage mode is stored in `state.json` and the other settings in `config.toml`. Clear the low-memory threshold to return to the idle time limit. You can also set the top-level `language` to `"en"` for English (the default) or `"zh-TW"` for Traditional Chinese. Manual edits take effect the next time you run sheepdg. This setting also applies to command-line help and cleanup output.

The top-level `usage_corner_first` and `usage_corner_second` keys accept `"claude"`, `"codex"`, or `"none"`. Missing or unrecognized values follow usage-page order. If both lines select the same agent, it appears on the first line only.

The top-level `usage_yellow_percent` and `usage_red_percent` keys each accept a whole number from 1 to 100. If the yellow threshold is higher than the red threshold, both take effect at the red threshold and the warning is red.

These are the defaults:

```toml
language = "en"
keep_awake = false
usage_corner = true
# usage_corner_first = "claude"
# usage_corner_second = "codex"
usage_yellow_percent = 75
usage_red_percent = 90

[cleanup]
idle_hours = 24
trash_days = 30
codex_days = 30
```

## Trash and cleanup

Trash shows deletion dates in your local time zone. Moving a conversation to Trash requires confirmation. For a running conversation, confirmation first closes its matched Herdr terminals. The agent records stay on disk. Restore returns the conversation to the catalog. For eligible conversations, Trash also offers permanent deletion after confirmation. Subagents and nested Codex conversations moved to Trash can be restored through **Manage → Trash**. Hiding a row removes it from its parent’s child count and keeps its files.

Closing a shell from its menu ends the terminal immediately after confirmation. Trash holds conversations only, and cleanup leaves unlabelled shells alone.

Permanent deletion removes the Trash entry and any sheepdg rename after the agent records are deleted.

- **Claude Code.** sheepdg removes the session's `<id>.jsonl` transcript and its matching `<id>/` directory under `projects/*/`. It removes lines whose `sessionId` matches from Claude's `history.jsonl`.
- **Codex.** sheepdg runs `codex delete --force <id>` with the configured `CODEX_HOME`. The Codex CLI handles removal of the session records.

The timer runs `sheepdg cleanup` hourly. Use `sheepdg cleanup --dry-run` to list the actions without applying them. By default, cleanup:

- Closes live Herdr terminals with a `sheepdg` label whose agent can resume and that have reported `idle` or `done` for over 24 hours. This step keeps their conversation records for resuming later.
- Permanently deletes eligible conversations that have been in Trash for over 30 days. Restore-only Trash entries are skipped.
- Permanently deletes other Codex conversations last updated over 30 days ago. Claude Code's own `cleanupPeriodDays` setting governs age-based retention for Claude conversations outside Trash.
- Removes run records whose parent conversation is gone, including parents deleted during cleanup.

A closed conversation takes a few seconds to start again. To keep idle conversations open until memory runs short, set `low_memory_mb` in `[cleanup]`, for example `low_memory_mb = 1500`. On Linux, `idle_hours` is then ignored: while less memory than that is available, cleanup closes the conversations that have been idle longest, one at a time, until there is enough. It leaves those that finished in the last 10 minutes. Run the timer more often for this, for example with `OnCalendar=*:0/5`.

Cleanup skips permanent deletion while sheepdg still sees a matching live terminal.

### Run records

A wrapper can record a delegated run in `runs/<unix-ms>-<random>.jsonl`, beside `state.json`. Use a unique suffix made of ASCII letters, digits, hyphens, or underscores. Write the first line with a newline before the run starts. Use registered lowercase agent IDs and the ID of the parent conversation.

```json
{"type":"sheepdg.run","agent":"codex","parent_agent":"claude","parent_id":"8d7c83ca-be4a-4526-b151-51cb4b00d793","folder":"/abs/working/dir","started_at_ms":1798254000000,"task":"The full task brief"}
```

Append the raw `codex exec --json` events as they arrive, one object per line. A `turn.completed` or failure event at the end marks the run finished. Otherwise the row shows as running for three minutes after the file's last modification. The row uses that modification time and the first line of the task. It appears below its parent across folders, with a preview of the task, steps, and final answer. Run records are read-only in the conversation view. Press Space to move it to Trash. Permanently deleting it from Trash removes the record file.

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
- [Claude Code](https://github.com/anthropics/claude-code) and [OpenAI Codex CLI](https://github.com/openai/codex) are the coding agents that sheepdg manages first.
- [Orca](https://github.com/stablyai/orca) shows how to start many of the other agents.
- [Ratatui](https://github.com/ratatui/ratatui) renders the terminal interface.

License notices for the other Rust crates are in [THIRD-PARTY-LICENSES](THIRD-PARTY-LICENSES).

sheepdg is an independent project with no affiliation with Herdr, Anthropic, or OpenAI. All trademarks belong to their respective owners.
