# sheepdg 設計

sheepdg 是一個在 herdr-core（`hc`）裡管理 Claude Code、Codex 和其他程式開發代理對話的終端機工具。
原始碼依 MIT 授權公開於 [GitHub](https://github.com/SC-47/sheepdg)。

## 基本

- 使用 Rust 和 ratatui，編譯為單一執行檔。
- sheepdg 必須透過 herdr-core（`hc`）啟動每段對話，並將對話終端機嵌入右側窗格。即使不使用手機也需要 `hc`。
- 電腦上用 sheepdg 管理對話；手機則透過 Tailscale 和 Herdr app 直接連到同一台電腦上的對話終端機，不需要在手機安裝或執行 sheepdg。
- 在電腦以 Super+Shift+A 開啟 sheepdg 終端機視窗（已開啟就聚焦）。選對話時在右側窗格 attach 到其 hc 終端機；離開連線後回到 sheepdg。
- 介面文字支援英文與繁體中文，預設為英文。
- Enter 跳出數字選單（1、2、3… 選動作）；電腦另外保留單鍵快捷鍵。不可有只能靠 Ctrl 才能做的事。

## 對話資料來源（只讀，刪除操作除外）

- Claude Code：`$CLAUDE_CONFIG_DIR`（預設 `~/.claude`）。對話在 `projects/<路徑非英數字元換成 ->/<uuid>.jsonl`；`history.jsonl` 只在永久刪除時清掉對應的行。resume：在該資料夾執行 `claude --resume <uuid>`。
- Codex：`$CODEX_HOME`（預設 `~/.codex`）。threads 在最新的 `state_*.sqlite`（有 `cwd` 等欄位），另有 `sessions/`、`archived_sessions/`、`session_index.jsonl`、`history.jsonl`。resume：`codex resume <id>`。刪除：`codex delete --force <id>`。
- 其他代理：每個代理是 `src/agent.rs` 的一行。讀得到歷史的，由各自的檔案說明格式（`pi.rs`、`qwen.rs`、`codebuddy.rs`、`claude.rs`、`database.rs`）；其餘只能啟動，執行時以終端機列出。只讀取，不刪除，讀取失敗不影響別的代理。
- 測試使用合成的對話紀錄。
- 無痕資料夾（sheepdg 狀態資料夾內的 `incognito`）、其子資料夾及其中的對話不會出現在清單。

## 清單

- 先依資料夾分組，再列對話。Claude 和 Codex 混在同一清單，每筆標明來源。
- 正在跑的對話（hc 裡有活著的終端機）標 ●，排最上面。
- 每個資料夾顯示最近 5 筆，其餘收在「更多…」。
- 已關掉的對話也列出，選了就 resume。
- 列出全部對話，不分是否在終端機互動過。
- 由其他對話衍生的對話縮排在上層對話底下，預設收合並標示數量，用 →／← 展開、收合。每個資料夾的 5 筆只計算最上層；排序依整棵樹的最新活動。
- 上層對話的來源：Claude 分支的 `forkedFrom`、背景對話與子程序的 `derived-from`、Claude 子代理的路徑 `<上層 id>/subagents/**/agent-*.jsonl`、Codex 的 `thread_spawn_edges`、`attached_thread_parent_id` 和 rollout 的 `session_meta`。沒有有效上層的原生對話留在最上層。
- Claude 子代理可預覽，也可按空白鍵移至垃圾桶。上層對話不在清單時也不列出。
- 標題來源依序：使用者改的名字 → agent 產生的標題 → 第一句使用者訊息。
- 對話預覽從最後五則訊息開始。Claude 子代理、巢狀 Codex 對話與委派執行紀錄上方顯示首個任務提示，下方依序顯示助理文字和單行工具呼叫，最後顯示助理回報。執行中的對話直接顯示即時終端機畫面。
- 預覽捲到已載入內容的頂端後，再向上捲動會載入前一頁，並標示是否已到開頭。向下可回到較新的頁面。切換選取列時釋放頁面。JSONL 每次最多讀 256 KiB 加一個位元組供辨認換行邊界；過大的單筆 JSON 紀錄可能略過。SQLite 每頁取五則訊息，另查一則判斷是否還有上一頁。
- 點一下畫面上看得到的網址或存在的檔案路徑，會用預設程式開啟。
- 清單只讀每個紀錄檔的開頭（到第一句使用者訊息）和結尾 128 KB，之後只讀新增的部分。預覽在選到對話時才讀。

## 資料夾

- 未分組的資料夾維持原有順序，先按釘選順序列出釘選的資料夾，再列出有對話或執行中終端機的資料夾。預設不釘選任何資料夾，開啟清單時選取第一列。
- 資料夾可以從清單隱藏（取消隱藏要有辦法做）。
- 在資料夾開新對話可選：Claude、Codex、無痕 Claude（`claude-incognito`）、無痕 Codex（`codex-incognito`）、bash，以及其他已安裝的代理。
  無痕兩個不管選哪個資料夾，腳本都固定在 sheepdg 狀態資料夾內的 `incognito` 跑，資料夾不存在時自動建立。

## 群組

- 群組依建立順序顯示在主清單上方。群組中的資料夾依加入順序縮排列出，即使沒有對話也保留。同一資料夾可加入多個群組，在各群組中顯示，只有未加入任何群組的資料夾才出現在下方的清單。
- 以 →／← 或對應快捷鍵展開、收合群組。搜尋會暫時展開含有相符資料夾或對話的群組。隱藏的資料夾在群組內也會隱藏。
- 群組列選單可改名或在確認後解散群組。資料夾列選單可加入現有或新群組，在群組內也可從該群組移除。名稱去除首尾空白後須非空且唯一。空群組會保留；解散群組只移除群組，資料夾與對話會保留。
- `state.json` 的 `groups` 陣列依序儲存各群組的 `name`、`folders`（完整路徑陣列）及收合時的 `collapsed: true`。舊檔案沒有 `groups` 欄位時視為空陣列。

## 操作

- 選正在跑的對話 → 在右側窗格 attach 到它的 hc 終端機；選已關的 → 開新 hc 終端機並 resume。
- sheepdg 開的 hc 終端機要加 label（例如 `sheepdg=1`、agent、session id），用來對應對話。
- 改名存在 sheepdg 自己的檔案，不改 agent 的紀錄。
- 只有刪除，沒有封存。刪除前要確認。刪除先進垃圾桶（sheepdg 自己記錄，對話從清單消失但檔案還在），可從垃圾桶救回。子代理與巢狀 Codex 對話在垃圾桶內只能還原，隱藏後會從上層對話的子項目數量扣除。可永久刪除的垃圾桶項目在 30 天後才會清除 agent 紀錄。

## 排程

- 在對話清單按 `gs` 開啟。只管理 systemd 使用者計時器。Claude 與 Codex 桌面版的排程由它們自己的程式管理。
- 只讀 `~/.config/systemd/user`，透過 `systemctl --user` 操作。改時間寫入 drop-in。`disable` 會移除連結型單元檔，所以暫停後要重新 `link`。結果取自 journal，因為 systemd 重開機後不保留。

## 快捷鍵

- 預設採 Vim 風格。`?` 開啟的快捷鍵頁列出全部按鍵，同時是說明和設定。使用者的修改存在 `config.toml` 的 `[keys]`，畫面提示會跟著改變。
- 任兩個功能不可共用按鍵，單鍵也不可與連續鍵的第一鍵相同。設定時遇到衝突必須由使用者決定。手動改壞設定檔時，全部改用預設並提出警告。
- Enter、Esc、數字鍵和文字編輯鍵不可修改，`q` 不可失去按鍵，確保一定能操作選單和離開。

## 設定

- 從主清單按 `m` 開啟管理選單。選項依序為 **1** 開啟資料夾、**2** 隱藏資料夾、**3** 垃圾桶、**4** 快捷鍵、**5** 關閉閒置對話、**6** 設定。
- 列選單只放該列物件的操作（群組、資料夾、對話、子代理、終端機）；涉及整個程式的功能放在管理選單。
- 設定頁按 Enter 修改所選項目，包括語言、保持喚醒、右下角額度開關、額度顯示模式、額度警示門檻和 `[cleanup]` 的數值。清空低記憶體門檻即可改用閒置時限。額度顯示模式立即寫入 `state.json`，其他設定立即寫入 `config.toml` 並保留其他欄位和註解。

## 保持喚醒

- 只在 sheepdg 開著且有 agent 工作時生效。子程序持有睡眠鎖，stdin 關閉就結束，所以 sheepdg 被強制關閉也會釋放。
- Try Omarchy 是 Mac 上的虛擬機，裡面的鎖管不到 macOS。Mac 端只看 Omarchy 的 Stay Awake，所以改為切換它。用標記檔區分是誰開的，用共享鎖讓最後一個 sheepdg 才關閉。

## 使用額度

- 主清單沿用底部兩行快捷鍵提示，在右側依額度明細順序各放一個代理，最多兩個。第一個可見區塊前以淡色標示模式，代理名稱對齊。未讀取、讀取失敗或未回報額度的代理不顯示。空間不足時，省略放不下的整個區塊，保留快捷鍵提示與模式所需的空間。
- 右下角各額度時段顯示短標籤及百分比，明細另有長條。部分填滿的格子以八分之一為單位。模型有獨立額度時，直接使用資料回報的模型名稱。長條平時使用前景色，達到警示門檻時使用對應的終端主題色。
- 右下角額度預設開啟，啟動時和每五分鐘透過背景讀取機制更新。關閉 `usage_corner` 後會隱藏額度並停止自動讀取，仍可按 `gu` 開啟明細。
- 在對話清單按 `gu` 開啟明細，按 Enter 或空白鍵切換剩餘與已使用，按 `r` 更新。「設定」的「額度顯示」切換同一選項，兩處共用 `state.json` 的 `usage_shows_used`，預設顯示剩餘量。
- 預設用到 75% 時以粗體與終端主題黃色提示並加上 ` !`，用到 90% 時改用紅色並加上 ` !!`。兩種顯示模式都依已使用比例判斷。兩個門檻可在「設定」調整，分別存於 `config.toml` 最外層的 `usage_yellow_percent` 和 `usage_red_percent`，有效範圍為 1 到 100。黃燈門檻若高於紅燈門檻，繪製時視為相同，優先顯示紅色警示。
- Claude 執行 `claude -p /usage`，Codex 透過 `codex app-server` 呼叫 `account/rateLimits/read`。兩者都在背景讀取，不送模型請求，sheepdg 不接觸登入憑證。
- 有獨立額度的模型（例如 Fable）自成一區，不與共用額度混在一起。
- 確認後，Codex 在背景透過 app-server 使用一次重置，完成後重新讀取額度。結果無法確認時，頁面保留同一個請求識別碼，重試時沿用才不會多扣一次。有明確結果後，下次重置會產生新的識別碼。
- Claude 的重置由 Claude Code 處理。確認後在右側開啟官方互動指令 `/limit-reset`，讓 Claude Code 依方案處理重置。sheepdg 不碰登入憑證或私有 API。

## 自動清理（`sheepdg cleanup` 子指令，systemd 使用者計時器每小時跑）

- 閒置超過 24 小時的對話終端機自動關掉（`hc kill`，對話紀錄保留，之後可 resume）。判斷方式：`hc get` 的 status 是 idle 或 done（做完但尚未查看），且 `status_ms` 超過 24 小時；hc 沒有最後輸入時間可查。只處理 sheepdg 開的終端機（有 `sheepdg` label）。
- 垃圾桶超過 30 天且可永久刪除的項目真正刪除。
- Codex 超過 30 天的舊對話刪除。Claude 靠它自己預設的 30 天（`cleanupPeriodDays`），sheepdg 不處理。
- 移除上層對話已不存在的委派執行紀錄，包含在本次清理中被刪除的上層對話。
- 提供 `--dry-run`，列出會做什麼但不動手。

## 存放位置

- 資料（改名、釘選、隱藏、群組、垃圾桶）：`~/.local/share/sheepdg/`（遵守 `XDG_DATA_HOME`）。
- 設定：`~/.config/sheepdg/config.toml`（遵守 `XDG_CONFIG_HOME`）。
- 語言使用設定檔最外層的 `language` 欄位，僅接受 `"en"`（預設的英文）和 `"zh-TW"`（繁體中文）。sheepdg 啟動時讀取設定，終端機介面、命令列說明、清理輸出和程式本身的錯誤訊息共用 `src/i18n.rs` 的翻譯表。對話內容和外部工具的輸出保留原文。

## 委派執行紀錄

外部腳本可在 `state.json` 旁的 `runs/<unix-ms>-<random>.jsonl` 記錄每次委派執行。檔名後半須唯一，可使用 ASCII 英文字母、數字、連字號或底線。開始執行前先寫入第一行並換行。請使用已登錄的小寫代理識別碼，以及上層對話的識別碼。

```json
{"type":"sheepdg.run","agent":"codex","parent_agent":"claude","parent_id":"8d7c83ca-be4a-4526-b151-51cb4b00d793","folder":"/abs/working/dir","started_at_ms":1798254000000,"task":"完整的任務說明"}
```

收到 `codex exec --json` 的原始事件時逐行附加，每行一個物件。結尾的 `turn.completed` 或失敗事件表示執行已結束。其餘紀錄在檔案最後修改後的三分鐘內顯示為執行中。清單使用檔案修改時間與任務首行，跨資料夾列在上層對話下方，並可預覽任務、步驟和最終回覆。按空白鍵可移至垃圾桶。從垃圾桶永久刪除時會移除紀錄檔。

紀錄不能開啟或接續。找不到上層對話時略過，標頭有未知代理時也略過。清單只讀取第一行（最多 1 MiB），近期更新的檔案另讀取末尾 8 KiB 判斷是否收到結束事件。選取紀錄時才載入預覽頁面。每個 `item.completed` 顯示一筆步驟，指令移除 `/bin/bash -lc` 包裝，結束代碼非零才顯示；指令輸出不顯示。Linux 監看紀錄目錄，檔案新增或更新後會自動重新整理。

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
