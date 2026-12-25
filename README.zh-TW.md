<p align="center"><img src="docs/icon/sheepdg.svg" alt="sheepdg" width="128"></p>

[English](README.md)

# sheepdg

**給 coding agent 對話用的終端機介面。**

瀏覽和管理 Claude Code 與 Codex 的對話，每段對話都在 [herdr](https://herdr.dev) 終端機中執行。sheepdg 將兩種對話依資料夾分組，介面支援英文與繁體中文。執行中的對話排在前面，並標上 ●。每個資料夾最多先顯示五筆對話，其餘收在「更多…」。

![電腦模式的對話清單、執行中的對話和訊息預覽](docs/screenshots/zh-TW/main-list.png)

## 用手機接續對話

sheepdg 會將每段對話都放在 herdr-core（`hc`）終端機中執行，讓你透過 Tailscale，在 Herdr iOS 或 Android app 接續同一個正在執行的 Claude Code 或 Codex 工作階段（[手機設定說明](https://herdr.dev/mobile/)）。電腦上只需使用 sheepdg，手機不必安裝 sheepdg。即使不使用手機也需要 `hc`，因為 sheepdg 透過它啟動並嵌入每段對話。

1. 在電腦安裝 `hc` 和 sheepdg。
2. 讓手機和電腦加入同一個 tailnet，並啟用 SSH 或 Tailscale SSH。
3. 在 Herdr app 新增這台電腦，再點選對話的終端機即可接續。

## 需求

- herdr-core（`hc`）
- Herdr 的 `PATH` 上有 Claude Code（`claude`）和 Codex（`codex`）。清理 Codex 對話需要支援 `codex delete --force` 的版本。
- 從原始碼編譯需要 Rust 和 Cargo

## 安裝

1. 先安裝 [herdr-core（`hc`）](https://github.com/herdrdev/herdr-core)。沒有 hc 時，sheepdg 會以 `Could not run hc ls` 結束。

   ```sh
   curl -fsSL https://releases.herdr.dev/core/install.sh | sh
   hc --version
   ```

2. 安裝 sheepdg。發布版只提供 Apple Silicon macOS 和 aarch64 Linux，其他平台請從原始碼編譯。

   **macOS（Apple Silicon）和 Linux（aarch64）**

   ```sh
   curl --proto '=https' --tlsv1.2 -LsSf https://github.com/SC-47/sheepdg/releases/latest/download/sheepdg-installer.sh | sh
   ```

若要從原始碼編譯並安裝，請在儲存庫根目錄執行以下指令。

```sh
cargo install --path . --locked
```

兩種方式都會把 `sheepdg` 裝到 `~/.cargo/bin`。如果 `which sheepdg` 顯示的仍是 `PATH` 中其他位置的舊版（例如 `~/.local/bin`），請刪除該舊版或以新版取代。

### Omarchy 快捷鍵

在 `~/.config/hypr/bindings.lua` 設定以下快捷鍵。按 **Super+Shift+A** 會開啟 sheepdg，或聚焦到已開啟的終端機視窗。如果安裝在其他位置，請調整執行檔路徑。

```lua
o.rebind("SUPER + SHIFT + A", "sheepdg", {
  tui = os.getenv("HOME") .. "/.cargo/bin/sheepdg",
  focus = true,
})
```

### 每小時清理計時器

服務會執行 `~/.local/bin/sheepdg`。啟用計時器前，可以先用 `sheepdg cleanup --dry-run` 查看會清理哪些項目。

```sh
cargo build --release --locked
install -Dm755 target/release/sheepdg "$HOME/.local/bin/sheepdg"
install -Dm644 contrib/systemd/sheepdg-cleanup.service "${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/sheepdg-cleanup.service"
install -Dm644 contrib/systemd/sheepdg-cleanup.timer "${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/sheepdg-cleanup.timer"
systemctl --user daemon-reload
systemctl --user enable --now sheepdg-cleanup.timer
```

如果自訂了 agent 或 XDG 路徑，請讓使用者服務也能讀到這些環境變數。

## 使用方式

sheepdg 分成左右兩欄。左欄是對話清單，右欄預覽所選對話：執行中的對話會顯示即時終端機畫面，只能看不能輸入；其他對話顯示訊息內容。開啟對話或點一下即時畫面，就會在右欄連上它，之後的按鍵、貼上和滑鼠都會傳給 Claude Code 或 Codex。按 F12 或點清單可回到清單。改選別的對話時，原本的對話會繼續在 hc 裡執行。拖拉中間的分隔線，或按 `<` 和 `>`，可以調整欄寬，sheepdg 會記住寬度。

### 快捷鍵

| 按鍵 | 動作 |
| --- | --- |
| ↑ 或 `k`、↓ 或 `j` | 在清單中上下移動，或捲動全寬預覽。 |
| `gg`／`G` | 跳到清單首列或末列，或跳到全寬預覽頂端或底端。在主清單也可接著按 `s` 完成 `gs`，或按 `u` 完成 `gu`。按其他鍵會取消等待中的 `g`。 |
| Ctrl+D／Ctrl+U | 在清單中向下或向上移動半頁，或捲動全寬預覽半頁。 |
| Enter | 開啟所選對話、顯示資料夾或命令列選單，或展開、收起「更多…」。清單為空時會開啟「管理」。 |
| 空白鍵 | 開啟所選項目的選單，或展開、收起「更多…」。 |
| →、`l`／←、`h` | 展開所選對話的子對話並移入／收合，或回到上層對話。 |
| `o` | 開啟所選對話或將焦點移至所選的命令列終端機。 |
| `c` | 從資料夾或對話列開啟「開新對話」選單。 |
| `p` | 開啟所選對話的全寬預覽。 |
| Ctrl+E 或 `]`、Ctrl+Y 或 `[` | 向下或向上捲動預覽一行。 |
| `/` | 搜尋標題和資料夾路徑。可輸入或貼上關鍵字，Backspace 刪除最後一個字元。Enter 保留篩選並回到清單操作。Esc 清除搜尋。 |
| `n`／`N` | 跳到下一筆或上一筆可見的搜尋結果，到達首尾時循環。未搜尋時會顯示提示。 |
| `f` | 在主清單切換全文搜尋。全文搜尋也會比對使用者與助理訊息、工具呼叫與結果，以及思考內容。比對完整片語且不區分大小寫，預覽會顯示命中片段。 |
| Ctrl+R | 在目前的搜尋範圍切換正規表示式，不區分大小寫。 |
| Ctrl+G | 以自然語言描述要找的對話。Enter 開始搜尋，Esc 取消或返回清單。 |
| Ctrl+L | 在主清單切換英文與繁體中文，並儲存語言設定。 |
| `r` | 更新清單，也適用於排程、垃圾桶和隱藏資料夾。 |
| `gs` | 從主清單開啟「排程」。 |
| `gu` | 從主清單開啟「使用額度」。 |
| `g,` | 從主清單開啟「快捷鍵」設定。 |
| `m` | 開啟「管理」。 |
| `0` 或 Esc | 取消數字選單，或離開排程、垃圾桶、隱藏資料夾和全寬預覽。Enter 和 `p` 也能關閉全寬預覽。在主清單按 Esc 會清除搜尋。 |
| F12 | 從已連線的終端機或預覽回到清單。 |
| `<` 和 `>` | 縮窄或加寬清單欄。 |
| `?` | 開啟快捷鍵說明。用 ↑／↓ 或 Ctrl+D／Ctrl+U 捲動，按 Esc、`q` 或 `?` 關閉。 |
| `q` | 離開 sheepdg。在說明中會關閉說明，輸入文字時會當成字元。 |

在「改名」和資料夾瀏覽器的路徑輸入畫面中，可以輸入或貼上文字。用 ←／→ 或 Home／End 移動游標，用 Backspace／Delete 編輯。Enter 儲存，Esc 取消。清空名稱再儲存可恢復原本的標題。

`▸3` 表示對話有 3 個收合的子對話。分支對話、子代理和其他由某段對話衍生的對話，都會列在該對話底下，即使工作資料夾不同也一樣。搜尋到子對話時，會自動展開上層對話。Claude Code 子代理無法單獨接續，只能預覽。背景對話的紀錄若沒有寫明上層對話，會留在最上層。

全文與正規表示式比對都在本機執行，無須安裝 ripgrep。描述搜尋透過 `claude -p` 產生數個搜尋片語，在本機搜尋 Claude Code 和 Codex 的對話紀錄，再將入選的標題與片段交給 Claude 排序。最多顯示五筆對話，每筆的預覽都會說明符合原因。隱藏資料夾、垃圾桶與無痕對話不在搜尋範圍內。

### 數字選單

開啟項目的選單後，按數字選擇動作。

| 選單 | 選項 |
| --- | --- |
| 對話操作 | **1** 開啟或繼續對話 · **2** 改名 · **3** 移至垃圾桶 · **4** 預覽 · **5** 管理 |
| 命令列操作 | **1** 切換至終端機 · **2** 確認後關閉終端機 |
| 資料夾操作 | **1** 開新對話 · **2** 釘選或取消釘選 · **3** 隱藏 · **4** 管理 |
| 開新對話 | **1** Claude · **2** Codex · **3** 無痕 Claude · **4** 無痕 Codex · **5** Bash |
| 管理 | **1** 瀏覽並新增資料夾 · **2** 隱藏資料夾 · **3** 垃圾桶 |

資料夾瀏覽器從所選列的資料夾開始，若無法使用該資料夾，就從家目錄開始。畫面只列出子資料夾，預設隱藏名稱以 `.` 開頭的資料夾。

| 按鍵 | 資料夾瀏覽器 |
| --- | --- |
| `j`／`k` 或 ↑／↓ | 移動選取項目。 |
| `l`、→ 或 Enter | 進入所選資料夾。 |
| `h`、← 或 Backspace | 回到上層資料夾。 |
| `gg`／`G`、Ctrl-D／Ctrl-U | 跳至頂端／底端，或往下／往上移動半頁。按其他鍵會取消等待中的 `g`。 |
| `/`、Enter | 在底部開啟搜尋欄。輸入部分資料夾名稱後按 Enter，往下跳至第一個符合的項目，到底端後從頂端繼續搜尋。搜尋不區分大小寫，清單仍顯示所有項目。 |
| `n`／`N` | 循環跳至下一個／上一個符合的項目。切換資料夾後會保留搜尋文字。 |
| Esc | 取消輸入搜尋文字，或關閉瀏覽器。 |
| `.`、`~` | 切換顯示隱藏資料夾，或跳到家目錄。 |
| Space 或 `a`、`A` | 按 Space 或 `a` 新增所選資料夾。按 `A` 新增目前資料夾。 |
| `p` 或 `:` | 編輯路徑，輸入欄會預填目前資料夾及結尾的路徑分隔符號。 |
| 垃圾桶 | 選取對話後按 Enter。**1** 還原 · **2** 永久刪除 |
| 確認 | **1** 確認 · **0** 取消 |

釘選的資料夾（◆）依釘選順序排在清單最前面。預設不釘選任何資料夾。sheepdg 會記住你新增或使用過的資料夾。在「隱藏資料夾」選取資料夾後按 Enter，可取消隱藏。

Herdr 中仍在執行的 bash、zsh、fish 和 sh 終端機，會以 ● 顯示在各自的工作資料夾。選取命令列項目即可監看，點選右側窗格或按 `o` 可將焦點移至終端機。標題與資料夾搜尋會比對終端機的標題、名稱和路徑。全文與描述搜尋僅涵蓋對話。

無痕選項需要 Herdr 的 `PATH` 上有 `claude-incognito` 和 `codex-incognito`。它們固定在 sheepdg 狀態資料夾內的 `incognito` 啟動，sheepdg 會在需要時自動建立。sheepdg 會從主清單和搜尋結果隱藏該資料夾、其子資料夾和其中的對話與命令列終端機。agent 實際寫入哪些紀錄由無痕指令決定。

## 排程

在主清單按 `gu` 可查看 Claude 與 Codex 各項訂閱額度的剩餘量和重置時間。Fable 這類有獨立額度的模型會分開列出。按 Enter 或空白鍵切換「剩餘」與「已用」，sheepdg 會記住選擇。數字來自 `claude -p /usage` 和 `codex app-server`，使用這兩個指令目前登入的帳號，不會送出模型請求。

Codex 還有重置次數時，按 `1` 或點「使用一次重置」，可先查看各項額度已用多少，再確認是否重置。使用後無法復原。如果無法確認結果，在同一頁再試一次不會多用一次重置。成功讀到 Claude 的額度時，按 `2` 或點「開啟 Claude Code 的額度重置」，確認後會在右側開啟 `/limit-reset`。依你的方案，Claude Code 可能會立刻使用一次重置。

在主清單按 `g,`，或在「管理」選「快捷鍵」，可以修改任何快捷鍵。選取一項後按 Enter，再按新的按鍵；連按兩鍵可設成 `gs` 這類連續鍵。如果按鍵已被使用，sheepdg 會指出是哪個功能，由你決定換一個按鍵，或把按鍵移過來。按 `R` 可全部還原預設。修改內容存在 `config.toml` 的 `[keys]`。Enter、Esc、數字鍵和文字編輯鍵固定不變。本說明列出的都是預設按鍵。

「管理」裡的「執行中不要睡眠」會在終端機清單有任何 agent 工作時，讓電腦不進入睡眠。預設關閉，而且只在 sheepdg 開著時有效。Linux 使用 `systemd-inhibit`，macOS 使用 `caffeinate`。在 Mac 上的 Try Omarchy 裡，還會開啟 Omarchy 的 Stay Awake，讓外層的 Mac 也保持喚醒；這段期間螢幕不會自動鎖定。工作結束後 sheepdg 會關掉它，但你自己開的不會動。闔上 Mac 螢幕時仍會睡眠。

「管理」裡的「關閉閒置對話」會結束所有已完成回合的 sheepdg 對話終端機，右側正在顯示的除外。這會釋放記憶體，也會停止對話中的背景指令。對話仍留在清單，之後可以接續。

「排程」也會列出 `~/.config/systemd/user` 裡你自己的 systemd 計時器，以及上次執行的結果。選單可暫停或啟用、立即執行、修改時間，或查看最近紀錄。新時間會存成附加設定（`<名稱>.timer.d/sheepdg.conf`），不會改動原本的單元檔。設有 `Persistent=true` 的計時器，在啟用或改時間後如果發現錯過了一次執行，會立刻補跑。

在主清單按 `gs` 可查看 Claude 與 Codex 排程。每筆排程會顯示規則、狀態、上次執行時間、已知的下次執行時間及工作資料夾。選取一列後按 Enter 或空白鍵開啟選單，再按 `1` 暫停或啟用，或按 `2` 開啟刪除確認。也可選取一列後直接按 `dd` 開啟同一確認視窗，再按 `1` 確認刪除。按 `r` 更新，按 Esc 返回。

Claude 排程來自 Claude 桌面版設定目錄下的 `claude-code-sessions` 和 `local-agent-mode-sessions`。Linux 的設定目錄是 `~/.config/Claude`，macOS 則是 `~/Library/Application Support/Claude`。Codex 自動化來自 `CODEX_HOME` 目錄下的 `sqlite/codex.db`，預設根目錄是 `~/.codex`。刪除排程後會保留 Claude 提示詞檔案或 Codex 執行紀錄。變更可能需要重新啟動對應的應用程式才會生效。

## 設定與資料

- 設定存在 `config.toml`，改名、資料夾偏好及垃圾桶存在 `state.json`。
- Linux 的設定檔位於 `$XDG_CONFIG_HOME/sheepdg`（預設 `~/.config/sheepdg`），狀態檔位於 `$XDG_DATA_HOME/sheepdg`（預設 `~/.local/share/sheepdg`）。
- macOS 的兩個檔案都位於 `~/Library/Application Support/sheepdg`。
- Claude Code 的對話紀錄和輸入歷史來自 `~/.claude` 下的 `projects/` 和 `history.jsonl`。可用 `CLAUDE_CONFIG_DIR` 指定其他根目錄。
- Codex 對話資訊來自最新的 `state_*.sqlite` 和 `session_index.jsonl`。對話紀錄來自 `sessions/`、`archived_sessions/`，以及資料庫列出的路徑。預設根目錄為 `~/.codex`，可用 `CODEX_HOME` 指定其他路徑。

在主清單按 Ctrl+L，可立即在英文與繁體中文之間切換，並將選擇儲存到 `config.toml`。也可以手動修改設定檔最外層的 `language`，`"en"` 為英文（預設），`"zh-TW"` 為繁體中文。手動修改後會在下次執行 sheepdg 時生效。這項設定也適用於命令列說明與清理輸出。

以下是預設值：

```toml
language = "en"

[cleanup]
idle_hours = 24
trash_days = 30
codex_days = 30
```

## 垃圾桶與清理

垃圾桶以本機時區顯示刪除日期。將對話移至垃圾桶前需要確認。如果對話正在執行，確認後會先關閉對應的 Herdr 終端機。agent 紀錄仍保留在磁碟上。還原後，對話會回到對話清單。也可以在垃圾桶選擇永久刪除，再確認執行。

從命令列選單確認關閉後，終端機會立即結束。垃圾桶只收錄對話，自動清理會保留未加上標籤的命令列終端機。

永久刪除移除 agent 紀錄後，也會移除垃圾桶項目和 sheepdg 裡的改名紀錄。

- **Claude Code。** sheepdg 會刪除 `projects/*/` 下該對話的 `<id>.jsonl` 紀錄和對應的 `<id>/` 目錄，也會從 Claude 的 `history.jsonl` 移除 `sessionId` 相符的行。
- **Codex。** sheepdg 會使用指定的 `CODEX_HOME` 執行 `codex delete --force <id>`。Codex CLI 負責移除對話紀錄。

計時器每小時執行 `sheepdg cleanup`。可用 `sheepdg cleanup --dry-run` 查看預計執行的動作。清理預設會：

- 關閉有 `sheepdg` 標籤、回報 `idle` 或 `done` 超過 24 小時且仍存活的 Herdr 終端機。這個步驟會保留對話紀錄，之後可繼續對話。
- 永久刪除在垃圾桶超過 30 天的對話。
- 永久刪除其他超過 30 天未更新的 Codex 對話。垃圾桶以外的 Claude 對話由 Claude Code 自己的 `cleanupPeriodDays` 設定決定保留期限。

如果 sheepdg 還能找到對應的執行中終端機，自動清理會跳過該對話的永久刪除。

## 開發

### push 前的檢查

CI 只在 Linux 上跑測試；macOS 的 release binary 在 Linux 上交叉編譯（`scripts/dist-build-macos.sh`），macOS 的測試則由 `.github/workflows/macos.yml` 每週跑一次。在 Mac 上連結 pre-push hook，每次 push 前會先跑格式檢查、Clippy 和測試：

```sh
ln -s ../../scripts/pre-push .git/hooks/pre-push
```

### 重新產生第三方授權聲明

更新相依套件後，請在儲存庫根目錄執行以下指令。

```sh
cargo install cargo-about --version 0.9.3 --locked --features cli
cargo about generate --locked --fail about.hbs --output-file THIRD-PARTY-LICENSES
```

### 重新產生截圖

請安裝 VHS、ttyd、FFmpeg、VHS 支援的 Chromium 系瀏覽器、Rust 和 Maple Mono NF CN 字型。在儲存庫根目錄執行：

```sh
scripts/screenshots.sh
```

腳本會編譯 sheepdg，並使用虛構對話、隔離的家目錄和假的 `hc` 執行 `docs/tapes/` 裡的錄製腳本。英文 PNG 存到 `docs/screenshots/en/`，繁體中文 PNG 存到 `docs/screenshots/zh-TW/`。

## 致謝

- [Herdr](https://herdr.dev) 與 [herdr-core](https://github.com/herdrdev/herdr-core) 提供 sheepdg 啟動並嵌入介面的終端機工作階段。
- [Claude Code](https://github.com/anthropics/claude-code) 與 [OpenAI Codex CLI](https://github.com/openai/codex) 是 sheepdg 管理對話的兩個程式開發代理。
- [Ratatui](https://github.com/ratatui/ratatui) 繪製終端機介面。

其他 Rust 套件的授權聲明見 [THIRD-PARTY-LICENSES](THIRD-PARTY-LICENSES)。

sheepdg 是獨立專案，與 Herdr、Anthropic 或 OpenAI 無隸屬關係。所有商標均屬各自的權利人所有。
