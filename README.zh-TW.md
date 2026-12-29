<p align="center"><img src="docs/icon/sheepdg.svg" alt="sheepdg" width="128"></p>

[English](README.md)

# sheepdg

**給 coding agent 對話用的終端機介面。**

瀏覽和管理 Claude Code、Codex 和[許多其他代理](#其他代理)的對話，每段對話都在 [herdr](https://herdr.dev) 終端機中執行。sheepdg 將對話依資料夾分組，介面支援英文與繁體中文。執行中的對話排在前面，並標上 ●。每個資料夾最多先顯示五筆對話，其餘收在「更多…」。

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

sheepdg 分成左右兩欄。左欄是對話清單，右欄顯示所選對話：執行中的對話會立刻顯示即時終端機畫面，其他對話顯示訊息內容。按鍵仍由清單接收，開啟對話或點一下終端機後，按鍵、貼上和滑鼠才會傳給代理。按 F12 或點清單可回到清單。改選別的對話時，原本的對話會繼續在 hc 裡執行。拖拉中間的分隔線，或按 `<` 和 `>`，可以調整欄寬，sheepdg 會記住寬度。只是監看時不會改變終端機的尺寸；終端機和窗格大小不同時，「監看」標題會顯示終端機的尺寸，並說明尺寸跟隨操作中的裝置。開啟對話後，終端機才會調成窗格的大小。

### 快捷鍵

| 按鍵 | 動作 |
| --- | --- |
| ↑ 或 `k`、↓ 或 `j` | 在清單中上下移動。 |
| `gg`／`G` | 跳到清單首列或末列。按其他鍵會取消等待中的 `g`。 |
| Ctrl+D／Ctrl+U | 在清單中向下或向上移動半頁。 |
| Enter | 開啟所選對話或命令列終端機、顯示群組或資料夾選單，或展開、收起「更多…」。清單為空時會開啟「管理」。 |
| 空白鍵 | 開啟所選項目的選單，或展開、收起「更多…」。 |
| →、`l`／←、`h` | 展開或收合群組及子對話。可移入已展開的群組或子對話，或回到上層對話。 |
| `c` | 從資料夾或對話列開啟「開新對話」選單。 |
| Ctrl+E 或 `]`、Ctrl+Y 或 `[` | 向下或向上捲動預覽一行。 |
| `/` | 搜尋標題和資料夾路徑。可輸入或貼上關鍵字，Backspace 刪除最後一個字元。Enter 保留篩選並回到清單操作。Esc 清除搜尋。 |
| `r` | 更新清單，也適用於排程、垃圾桶和隱藏資料夾。 |
| `gs` | 從主清單開啟「排程」。 |
| `gu` | 從主清單開啟「使用額度」。 |
| `m` | 開啟「管理」。 |
| `0` 或 Esc | 取消數字選單，或從其他頁面返回。在主清單按 Esc 會清除搜尋。 |
| F12 | 從已連線的終端機回到清單。 |
| `<` 和 `>` | 縮窄或加寬清單欄。 |
| `?` 或 `g,` | 查看並修改所有快捷鍵。 |
| `q` | 離開 sheepdg。輸入文字時會當成字元。 |

在「改名」、「新增群組」和資料夾瀏覽器的路徑輸入畫面中，可以輸入或貼上文字。用 ←／→ 或 Home／End 移動游標，用 Backspace／Delete 編輯。Enter 儲存，Esc 取消。清空對話名稱再儲存可恢復原本的標題。群組名稱須填寫且不得重複。

`▸3` 表示對話有 3 個收合的子對話。分支對話、子代理和其他由某段對話衍生的對話，都會列在該對話底下，即使工作資料夾不同也一樣。符合標題篩選的子對話會自動展開上層對話。選取 Claude Code 子代理可查看預覽，按空白鍵可將它移至垃圾桶。委派執行紀錄也列在上層對話下方，可在該處預覽。

對話預覽先顯示最近五則訊息。Claude Code 子代理和巢狀 Codex 對話則會在助理文字與工具呼叫的時間順序紀錄上方顯示任務。向上捲動可讀取更早的內容，向下捲動可回到較新的內容。預覽會標示是否還有更早的內容，以及是否已到對話開頭。切換選取列時會釋放已讀取的頁面。

標題與資料夾篩選都在本機執行。隱藏資料夾、垃圾桶與無痕對話不會列出。

### 數字選單

開啟項目的選單後，按數字選擇動作。

列選單只放該列物件（群組、資料夾、對話、子代理或終端機）的操作。整個程式的功能在管理選單，按 `m` 開啟。

| 選單 | 選項 |
| --- | --- |
| 對話操作 | **1** 開啟或繼續對話 · **2** 改名 · **3** 移至垃圾桶 |
| 終端機操作 | **1** 切換至終端機 · **2** 確認後關閉終端機 |
| 群組操作 | **1** 改名 · **2** 解散群組（需確認） |
| 資料夾操作 | **1** 開新對話 · **2** 釘選或取消釘選 · **3** 隱藏 · **4** 加入群組… · **5** 從此群組移除（在群組內） |
| 開新對話 | **1** Claude · **2** Codex · **3** 無痕 Claude · **4** 無痕 Codex · **5** Bash · **6** 起為其他已安裝的代理 |
| 子代理操作 | **1** 移至垃圾桶 |
| 管理 | **1** 開啟資料夾 · **2** 隱藏資料夾 · **3** 垃圾桶 · **4** 快捷鍵 · **5** 關閉閒置對話 · **6** 設定 |

資料夾瀏覽器從所選列的資料夾開始，若無法使用該資料夾，就從家目錄開始。畫面只列出子資料夾，預設隱藏名稱以 `.` 開頭的資料夾。

| 按鍵 | 資料夾瀏覽器 |
| --- | --- |
| `j`／`k` 或 ↑／↓ | 移動選取項目。 |
| `l`、→ 或 Enter | 進入所選資料夾。 |
| `h`、← 或 Backspace | 回到上層資料夾。 |
| `gg`／`G`、Ctrl-D／Ctrl-U | 跳至頂端／底端，或往下／往上移動半頁。按其他鍵會取消等待中的 `g`。 |
| `/`、Enter | 在底部開啟搜尋欄。輸入部分資料夾名稱後按 Enter，往下跳至第一個符合的項目，到底端後從頂端繼續搜尋。搜尋不區分大小寫，清單仍顯示所有項目。再按一次 `/` 和 Enter 可跳至下一個。 |
| Esc | 取消輸入搜尋文字，或關閉瀏覽器。 |
| `.`、`~` | 切換顯示隱藏資料夾，或跳到家目錄。 |
| Space 或 `a`、`A` | 按 Space 或 `a` 使用所選資料夾，按 `A` 使用目前資料夾。接著會開啟它的選單。 |
| `:` | 編輯路徑，輸入欄會預填目前資料夾及結尾的路徑分隔符號。 |
| 垃圾桶 | 選取對話後按 Enter。**1** 還原 · **2** 永久刪除 |
| 確認 | **1** 確認 · **0** 取消 |

群組可收納任意路徑的資料夾，依建立順序排在未分組的資料夾之前。同一資料夾可出現在多個群組。在資料夾選單選「加入群組…」，即可選擇現有群組或新增群組。群組內按加入順序列出資料夾，即使其中沒有對話也會列出。空群組會保留直到解散。解散群組會保留資料夾與對話，未加入其他群組的資料夾依原本的清單規則顯示。

清單會記住群組的收合狀態。搜尋時，含有相符資料夾或對話的群組會暫時展開。隱藏的資料夾在群組內也會隱藏。在「隱藏資料夾」選取資料夾後按 Enter，可取消隱藏。

未分組的資料夾中，釘選項目（◆）依釘選順序排在前面。預設不釘選任何資料夾。未分組且沒有對話或執行中終端機的資料夾，在釘選時才會顯示。

Herdr 中仍在執行的 bash、zsh、fish 和 sh 終端機，會以 ● 顯示在各自的工作資料夾。選取命令列項目即可監看，點選右側窗格或按 Enter 可將焦點移至終端機。標題與資料夾篩選會比對終端機的標題、名稱和路徑。

無痕選項需要 Herdr 的 `PATH` 上有 `claude-incognito` 和 `codex-incognito`。它們固定在 sheepdg 狀態資料夾內的 `incognito` 啟動，sheepdg 會在需要時自動建立。sheepdg 會從主清單隱藏該資料夾、其子資料夾和其中的對話與命令列終端機。agent 實際寫入哪些紀錄由無痕指令決定。

## 其他代理

啟動 sheepdg 時，指令已在 `PATH` 上的代理會出現在「開新對話」選單的 Bash 之後。第九個選項以後，按畫面上顯示的字母選取。

| 支援程度 | 代理 |
| --- | --- |
| 列出、預覽和接續對話 | CodeBuddy、Devin、Kilo Code、MiMo Code、OMP、OpenCode、OpenCode 2、Pi、Prime Agent、Qoder、Qoder CN、Qwen Code、ZCode |
| 啟動與監看 | Aider、Amp、Ante、Antigravity、Auggie、Autohand、Cline、Codebuff、Command Code、Continue、Crush、Cursor、Droid、DSH、Freebuff、Gemini、GitHub Copilot、Goose、Grok、Hermes、Jcode、Kimi、Kiro、MiniMax Code、Mistral Vibe、Muse、OpenClaude、OpenClaw、Reasonix、Rovo Dev、Trae |

第二類代理執行時會以終端機列出，不會顯示過去的對話，所以 sheepdg 不會因閒置而關閉它的終端機。

sheepdg 只從預設資料夾讀取這些代理的紀錄，不會刪除。將對話移至垃圾桶只是在 sheepdg 裡隱藏它。如果讀不到某個代理的紀錄，清單會保留上次讀到的內容，手動更新時會顯示原因。

這些代理是用依照原始碼或文件製作的範例檔測試，沒有用代理本身測試。

## 使用額度

主清單底部兩行快捷鍵提示的右側最多顯示兩個代理的額度，預設依額度明細順序排列。可在「設定」的「右下角第一行」和「右下角第二行」各選一個代理，或選「不顯示」讓該行留空。各時段以對齊欄位顯示百分比。預設用到 75% 時以粗體黃色顯示百分比並加上 ` !`，用到 90% 時改用粗體紅色並加上 ` !!`。兩個門檻都可在「設定」調整。空間不足時，若整組額度無法放在快捷鍵提示旁，便不顯示該組。啟動時及每五分鐘只更新右下角選定的代理，按 `gu` 仍可讀取所有代理的額度。第一個畫面會顯示尚未到重置時間的上次讀取結果，沒有可用數值的欄位以淡色破折號占位。更新期間仍會顯示右下角額度。在「設定」關閉「顯示右下角額度」即可隱藏並停止自動讀取。

在主清單按 `gu` 可查看 Claude 與 Codex 各項訂閱額度的剩餘量和重置時間。額度明細沿用右下角的警示門檻。達到門檻時，時段名稱、長條與百分比會以粗體顯示，長條和百分比會使用終端主題的黃色或紅色，百分比後也會加上對應標記。Fable 這類有獨立額度的模型會分開列出。在額度明細按 Enter 或空白鍵，或在「設定」修改「額度顯示」，即可切換剩餘量與已使用量。兩處共用儲存的選擇，預設顯示剩餘量。兩種顯示模式都依已使用比例判斷是否顯示警示。數字來自 `claude -p /usage` 和 `codex app-server`，使用這兩個指令目前登入的帳號，不會送出模型請求。

Codex 還有重置次數時，按 `3` 或點「使用一次重置」，可先查看各項額度已用多少，再確認是否重置。使用後無法復原。如果無法確認結果，在同一頁再試一次不會多用一次重置。成功讀到 Claude 的額度時，按 `2` 或點「開啟 Claude Code 的額度重置」，確認後會在右側開啟 `/limit-reset`。依你的方案，Claude Code 可能會立刻使用一次重置。

## 修改快捷鍵

在主清單按 `?` 或 `g,`，或在「管理」選「快捷鍵」，可以修改任何快捷鍵。選取一項後按 Enter，再按新的按鍵；連按兩鍵可設成 `gs` 這類連續鍵。如果按鍵已被使用，sheepdg 會指出是哪個功能，由你決定換一個按鍵，或把按鍵移過來。按 `R` 可全部還原預設。修改內容存在 `config.toml` 的 `[keys]`。Enter、Esc、數字鍵和文字編輯鍵固定不變。本說明列出的都是預設按鍵。

## 執行中的代理

「設定」裡的「執行中不要睡眠」會在終端機清單有任何 agent 工作時，讓電腦不進入睡眠。預設關閉，而且只在 sheepdg 開著時有效。Linux 使用 `systemd-inhibit`，macOS 使用 `caffeinate`。在 Mac 上的 Try Omarchy 裡，還會開啟 Omarchy 的 Stay Awake，讓外層的 Mac 也保持喚醒；這段期間螢幕不會自動鎖定。工作結束後 sheepdg 會關掉它，但你自己開的不會動。闔上 Mac 螢幕時仍會睡眠。

「管理」裡的「關閉閒置對話」會結束所有已完成回合的 sheepdg 對話終端機，右側正在顯示的除外。這會釋放記憶體，也會停止對話中的背景指令。如果代理還在等它用 `hc run` 啟動的幫手，對話就不會被關閉。對話仍留在清單，之後可以接續。無痕對話不會被關閉。

## 排程

在主清單按 `gs` 可查看每筆排程的規則、狀態、上次與下次執行時間及工作資料夾。選取一列後按 Enter 或空白鍵開啟選單，按 `r` 更新，按 Esc 返回。

「排程」會列出 `~/.config/systemd/user` 裡你自己的 systemd 計時器，以及上次執行的結果。選單可暫停或啟用、立即執行、修改時間，或查看最近紀錄。新時間會存成附加設定（`<名稱>.timer.d/zz-sheepdg.conf`），不會改動原本的單元檔。設有 `Persistent=true` 的計時器，在啟用或改時間後如果發現錯過了一次執行，會立刻補跑。

## 設定與資料

- 設定存在 `config.toml`，額度顯示模式、改名、資料夾偏好、群組及垃圾桶存在 `state.json`。
- Linux 的設定檔位於 `$XDG_CONFIG_HOME/sheepdg`（預設 `~/.config/sheepdg`），狀態檔位於 `$XDG_DATA_HOME/sheepdg`（預設 `~/.local/share/sheepdg`）。
- macOS 的設定與資料都位於 `~/Library/Application Support/sheepdg`。
- Claude Code 的對話紀錄來自 `~/.claude` 下的 `projects/`。可用 `CLAUDE_CONFIG_DIR` 指定其他根目錄。
- `PI_CODING_AGENT_DIR`、`PRIME_AGENT_CODING_AGENT_DIR`、`QWEN_HOME`、`CODEBUDDY_CONFIG_DIR`、`QODER_CONFIG_DIR` 和 `QODERCN_CONFIG_DIR` 可指定各該代理的資料夾。
- Codex 對話資訊來自最新的 `state_*.sqlite` 和 `session_index.jsonl`。對話紀錄來自 `sessions/`、`archived_sessions/`，以及資料庫列出的路徑。預設根目錄為 `~/.codex`，可用 `CODEX_HOME` 指定其他路徑。

在「管理」選 **6 設定**，可修改語言、保持喚醒、右下角額度開關及各行代理、額度顯示模式、額度警示門檻和自動清理數值。選取項目後按 Enter 修改，變更會立刻儲存。額度顯示模式存於 `state.json`，其他設定存於 `config.toml`。清空低記憶體門檻即可改用閒置時限。也可以手動修改設定檔最外層的 `language`，`"en"` 為英文（預設），`"zh-TW"` 為繁體中文。手動修改後會在下次執行 sheepdg 時生效。這項設定也適用於命令列說明與清理輸出。

設定檔最外層的 `usage_corner_first` 和 `usage_corner_second` 可設為 `"claude"`、`"codex"` 或 `"none"`。未設定或名稱無法辨識時，依額度明細順序選取。兩行選到同一個代理時，只在第一行顯示。

設定檔最外層的 `usage_yellow_percent` 和 `usage_red_percent` 都接受 1 到 100 的整數。黃燈門檻若高於紅燈門檻，達到紅燈門檻時會直接顯示紅色警示。

以下是預設值：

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

## 垃圾桶與清理

垃圾桶以本機時區顯示刪除日期。將對話移至垃圾桶前需要確認。如果對話正在執行，確認後會先關閉對應的 Herdr 終端機。agent 紀錄仍保留在磁碟上。還原後，對話會回到對話清單。符合條件的對話也可在垃圾桶選擇永久刪除，再確認執行。移至垃圾桶的子代理與巢狀 Codex 對話可從「管理 → 垃圾桶」還原。隱藏後會從上層對話的子項目數量扣除，檔案會保留。

從命令列選單確認關閉後，終端機會立即結束。垃圾桶只收錄對話，自動清理會保留未加上標籤的命令列終端機。

永久刪除移除 agent 紀錄後，也會移除垃圾桶項目和 sheepdg 裡的改名紀錄。

- **Claude Code。** sheepdg 會刪除 `projects/*/` 下該對話的 `<id>.jsonl` 紀錄和對應的 `<id>/` 目錄，也會從 Claude 的 `history.jsonl` 移除 `sessionId` 相符的行。
- **Codex。** sheepdg 會使用指定的 `CODEX_HOME` 執行 `codex delete --force <id>`。Codex CLI 負責移除對話紀錄。

計時器每小時執行 `sheepdg cleanup`。可用 `sheepdg cleanup --dry-run` 查看預計執行的動作。清理預設會：

- 關閉有 `sheepdg` 標籤、回報 `idle` 或 `done` 超過 24 小時且仍存活的 Herdr 終端機。這個步驟會保留對話紀錄，之後可繼續對話。
- 永久刪除在垃圾桶超過 30 天且可永久刪除的對話，跳過只能還原的項目。
- 永久刪除其他超過 30 天未更新的 Codex 對話。垃圾桶以外的 Claude 對話由 Claude Code 自己的 `cleanupPeriodDays` 設定決定保留期限。
- 移除上層對話已不存在的執行紀錄，包含在本次清理中被刪除的上層對話。

關閉後的對話要幾秒才能重新開啟。如果想讓閒置對話一直開著，等記憶體不足時才關閉，可在 `[cleanup]` 設定 `low_memory_mb`，例如 `low_memory_mb = 1500`。在 Linux 上，這時會忽略 `idle_hours`：可用記憶體低於這個數字時，才從閒置最久的對話開始逐一關閉，夠用就停。最近 10 分鐘內才結束工作的對話不會關閉。計時器要跑得更頻繁才有用，例如 `OnCalendar=*:0/5`。

如果 sheepdg 還能找到對應的執行中終端機，自動清理會跳過該對話的永久刪除。

### 委派執行紀錄

外部腳本可在 `state.json` 旁的 `runs/<unix-ms>-<random>.jsonl` 記錄每次委派執行。檔名後半須唯一，可使用 ASCII 英文字母、數字、連字號或底線。開始執行前先寫入第一行並換行。請使用已登錄的小寫代理識別碼，以及上層對話的識別碼。

```json
{"type":"sheepdg.run","agent":"codex","parent_agent":"claude","parent_id":"8d7c83ca-be4a-4526-b151-51cb4b00d793","folder":"/abs/working/dir","started_at_ms":1798254000000,"task":"完整的任務說明"}
```

收到 `codex exec --json` 的原始事件時逐行附加，每行一個物件。結尾的 `turn.completed` 或失敗事件表示執行已結束。其餘紀錄在檔案最後修改後的三分鐘內顯示為執行中。清單使用檔案修改時間與任務首行，跨資料夾列在上層對話下方，並可預覽任務、步驟和最終回覆。執行紀錄只能預覽。按空白鍵可移至垃圾桶。從垃圾桶永久刪除時會移除紀錄檔。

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
- [Claude Code](https://github.com/anthropics/claude-code) 與 [OpenAI Codex CLI](https://github.com/openai/codex) 是 sheepdg 主要管理的兩個程式開發代理。
- [Orca](https://github.com/stablyai/orca) 提供了許多其他代理的啟動方式。
- [Ratatui](https://github.com/ratatui/ratatui) 繪製終端機介面。

其他 Rust 套件的授權聲明見 [THIRD-PARTY-LICENSES](THIRD-PARTY-LICENSES)。

sheepdg 是獨立專案，與 Herdr、Anthropic 或 OpenAI 無隸屬關係。所有商標均屬各自的權利人所有。
