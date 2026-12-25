# sheepdg 設計

sheepdg 是一個在 herdr-core（`hc`）裡管理 Claude Code 和 Codex 對話的終端機工具。
原始碼依 MIT 授權公開於 [GitHub](https://github.com/SC-47/sheepdg)。

## 基本

- 使用 Rust 和 ratatui，編譯為單一執行檔。
- sheepdg 必須透過 herdr-core（`hc`）啟動每段對話，並將對話終端機嵌入右側窗格。即使不使用手機也需要 `hc`。
- 電腦上用 sheepdg 管理對話；手機則透過 Tailscale 和 Herdr app 直接連到同一台電腦上的對話終端機，不需要在手機安裝或執行 sheepdg。
- 在電腦以 Super+Shift+A 開啟 sheepdg 終端機視窗（已開啟就聚焦）。選對話時在右側窗格 attach 到其 hc 終端機；離開連線後回到 sheepdg。
- 介面文字支援英文與繁體中文，預設為英文。
- Enter 跳出數字選單（1、2、3… 選動作）；電腦另外保留單鍵快捷鍵。不可有只能靠 Ctrl 才能做的事。

## 對話資料來源（只讀，刪除操作除外）

- Claude Code：`$CLAUDE_CONFIG_DIR`（預設 `~/.claude`）。對話在 `projects/<路徑非英數字元換成 ->/<uuid>.jsonl`，輸入歷史在 `history.jsonl`（有 `project`、`sessionId`）。resume：在該資料夾執行 `claude --resume <uuid>`。
- Codex：`$CODEX_HOME`（預設 `~/.codex`）。threads 在最新的 `state_*.sqlite`（有 `cwd` 等欄位），另有 `sessions/`、`archived_sessions/`、`session_index.jsonl`、`history.jsonl`。resume：`codex resume <id>`。刪除：`codex delete --force <id>`。
- 測試使用合成的對話紀錄。
- 無痕資料夾（sheepdg 狀態資料夾內的 `incognito`）、其子資料夾及其中的對話不會出現在清單或搜尋結果。

## 清單

- 先依資料夾分組，再列對話。Claude 和 Codex 混在同一清單，每筆標明來源。
- 正在跑的對話（hc 裡有活著的終端機）標 ●，排最上面。
- 每個資料夾顯示最近 5 筆，其餘收在「更多…」。
- 已關掉的對話也列出，選了就 resume。
- 列出全部對話，不分是否在終端機互動過。
- 由其他對話衍生的對話縮排在上層對話底下，預設收合並標示數量，用 →／← 展開、收合。每個資料夾的 5 筆只計算最上層；排序依整棵樹的最新活動。
- 上層對話的來源：Claude 分支的 `forkedFrom`、背景對話與子程序的 `derived-from`、Claude 子代理的路徑 `<上層 id>/subagents/**/agent-*.jsonl`、Codex 的 `thread_spawn_edges`、`attached_thread_parent_id` 和 rollout 的 `session_meta`。沒有記錄就留在最上層，不推測。
- Claude 子代理只能預覽，不能開啟、改名或刪除；上層對話不在清單時也不列出。
- 標題來源依序：使用者改的名字 → agent 產生的標題 → 第一句使用者訊息。
- 旁邊預覽最後幾則訊息。
- 搜尋預設只搜標題和資料夾，一個按鍵切換成全文搜尋。

## 資料夾

- 釘選 + 自動記住最近用過的。預設不釘選任何資料夾。釘選的資料夾依釘選順序排在清單最前面，開啟清單時選取第一列。
- 資料夾可以從清單隱藏（取消隱藏要有辦法做）。
- 在資料夾開新對話可選：Claude、Codex、無痕 Claude（`claude-incognito`）、無痕 Codex（`codex-incognito`）、bash。
  無痕兩個不管選哪個資料夾，腳本都固定在 sheepdg 狀態資料夾內的 `incognito` 跑，資料夾不存在時自動建立。

## 操作

- 選正在跑的對話 → 在右側窗格 attach 到它的 hc 終端機；選已關的 → 開新 hc 終端機並 resume。
- sheepdg 開的 hc 終端機要加 label（例如 `sheepdg=1`、agent、session id），用來對應對話。
- 改名存在 sheepdg 自己的檔案，不改 agent 的紀錄。
- 只有刪除，沒有封存。刪除前要確認。刪除先進垃圾桶（sheepdg 自己記錄，對話從清單消失但檔案還在），可從垃圾桶救回；30 天後才真正刪掉 agent 的紀錄。

## 排程

- 在對話清單按 `gs` 開啟排程，合併顯示 Claude 與 Codex 的規則、狀態、執行時間和工作資料夾。`gg` 跳到首列，其他按鍵會取消等待中的 `g` 並照常處理。
- 在排程清單按 Enter 或空白鍵開啟所選排程的選單，按 `dd` 直接開啟刪除確認，按 `r` 更新，按 Esc 返回對話清單。
- Claude 排程來自桌面版設定目錄的 `claude-code-sessions/*/*/scheduled-tasks.json` 和 `local-agent-mode-sessions/*/*/scheduled-tasks.json`。變更時重新讀取檔案，更新指定項目後以暫存檔原子替換，保留其他欄位。
- Codex 排程來自 `$CODEX_HOME/sqlite/codex.db` 的 `automations` 表格。列表以唯讀方式開啟資料庫，暫停、啟用和刪除只修改指定排程。
- 刪除前在終端機內確認，保留 Claude 提示詞檔案與 Codex 執行紀錄。變更可能需要重新啟動對應的應用程式。

- systemd 使用者計時器也列入排程，只讀 `~/.config/systemd/user`，透過 `systemctl --user` 操作。改時間寫入 drop-in。`disable` 會移除連結型單元檔，所以暫停後要重新 `link`。結果取自 journal，因為 systemd 重開機後不保留。

## 快捷鍵

- 預設採 Vim 風格。使用者的修改存在 `config.toml` 的 `[keys]`，畫面提示會跟著改變。
- 任兩個功能不可共用按鍵，單鍵也不可與連續鍵的第一鍵相同。設定時遇到衝突必須由使用者決定。手動改壞設定檔時，全部改用預設並提出警告。
- Enter、Esc、數字鍵和文字編輯鍵不可修改，`q` 不可失去按鍵，確保一定能操作選單和離開。

## 保持喚醒

- 只在 sheepdg 開著且有 agent 工作時生效。子程序持有睡眠鎖，stdin 關閉就結束，所以 sheepdg 被強制關閉也會釋放。
- Try Omarchy 是 Mac 上的虛擬機，裡面的鎖管不到 macOS。Mac 端只看 Omarchy 的 Stay Awake，所以改為切換它。用標記檔區分是誰開的，用共享鎖讓最後一個 sheepdg 才關閉。

## 使用額度

- 在對話清單按 `gu` 開啟，按 Enter 或空白鍵切換剩餘與已用（預設剩餘，存在 `state.json`），按 `r` 更新。
- Claude 執行 `claude -p /usage`，Codex 透過 `codex app-server` 呼叫 `account/rateLimits/read`。兩者都在背景讀取，不送模型請求，sheepdg 不接觸登入憑證。
- 有獨立額度的模型（例如 Fable）自成一區，不與共用額度混在一起。
- 確認後，Codex 在背景透過 app-server 使用一次重置，完成後重新讀取額度。結果無法確認時，頁面保留同一個請求識別碼，重試時沿用才不會多扣一次。有明確結果後，下次重置會產生新的識別碼。
- Claude 的重置由 Claude Code 處理。確認後在右側開啟官方互動指令 `/limit-reset`，讓 Claude Code 依方案處理重置。sheepdg 不碰登入憑證或私有 API。

## 自動清理（`sheepdg cleanup` 子指令，systemd 使用者計時器每小時跑）

- 閒置超過 24 小時的對話終端機自動關掉（`hc kill`，對話紀錄保留，之後可 resume）。判斷方式：`hc get` 的 status 是 idle 或 done（做完但尚未查看），且 `status_ms` 超過 24 小時；hc 沒有最後輸入時間可查。只處理 sheepdg 開的終端機（有 `sheepdg` label）。
- 垃圾桶超過 30 天的對話真正刪除。
- Codex 超過 30 天的舊對話刪除。Claude 靠它自己預設的 30 天（`cleanupPeriodDays`），sheepdg 不處理。
- 提供 `--dry-run`，列出會做什麼但不動手。

## 存放位置

- 資料（改名、釘選、隱藏、最近資料夾、垃圾桶）：`~/.local/share/sheepdg/`（遵守 `XDG_DATA_HOME`）。
- 設定：`~/.config/sheepdg/config.toml`（遵守 `XDG_CONFIG_HOME`）。
- 語言使用設定檔最外層的 `language` 欄位，僅接受 `"en"`（預設的英文）和 `"zh-TW"`（繁體中文）。sheepdg 啟動時讀取設定，終端機介面、命令列說明、清理輸出和程式本身的錯誤訊息共用 `src/i18n.rs` 的翻譯表。對話內容和外部工具的輸出保留原文。

## hc 參考

`hc run [--bg] [--cwd] [--name] [--label k=v] [--rm] [--keep] [--outlive-parent] <cmd>`、`hc ls [--all]`（JSON，欄位 `address`）、
`hc get`、`hc attach [t]`（Ctrl+\ 離開）、`hc read`、`hc kill <t>`、`hc rm <t>`（kill/rm 一次一個）、`hc label`、
`hc send`、`hc keys <t> <keys...>`、`hc wait`、`hc events`。環境變數 `HC_TERMINAL_ID` 是目前所在的 hc 終端機。

## 測試

- 單元測試與整合測試涵蓋對話讀取、清單、設定、啟動及清理等行為。
- 畫面測試：ratatui `TestBackend` 輸出純文字快照比對，預設為英文，另有繁體中文畫面快照。
- 整合測試：暫存資料夾假造 `~/.claude`、`~/.codex`；假的 `hc` 放進 PATH 記錄被呼叫的指令。測試絕不碰真實的家目錄資料。
- 截圖以 VHS 腳本搭配合成資料錄製，PNG 分別存於 `docs/screenshots/en/` 和 `docs/screenshots/zh-TW/`。

## 文件

- `README.md`（英文）和 `README.zh-TW.md`（繁中），內容一致，最上面互相連結；
  包含簡介與截圖、安裝（編譯、快捷鍵、systemd 計時器）、使用（快捷鍵與手機數字選單）、設定與資料位置、刪除／垃圾桶／自動清理。
