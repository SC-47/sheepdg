//! English and Traditional Chinese strings owned by sheepdg.

use std::{borrow::Cow, cell::Cell, fmt};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub enum Language {
    #[default]
    #[serde(rename = "en")]
    English,
    #[serde(rename = "zh-TW")]
    TraditionalChinese,
}

#[derive(Clone, Copy, Debug)]
pub struct Translation<T> {
    english: T,
    traditional_chinese: T,
}

impl<T> Translation<T> {
    /// The text in the language of this thread.
    pub fn get(self) -> T {
        match Language::current() {
            Language::English => self.english,
            Language::TraditionalChinese => self.traditional_chinese,
        }
    }
}

impl<T: Into<Cow<'static, str>>> Translation<T> {
    pub fn diagnostic(self) -> Diagnostic {
        Diagnostic {
            text: Translation {
                english: self.english.into(),
                traditional_chinese: self.traditional_chinese.into(),
            },
            source: None,
        }
    }

    pub(crate) fn caused_by(self, source: impl Into<Error>) -> Diagnostic {
        Diagnostic {
            source: Some(source.into()),
            ..self.diagnostic()
        }
    }
}

/// An app-owned error retains both translations across library and worker boundaries.
#[derive(Debug)]
pub struct Diagnostic {
    text: Translation<Cow<'static, str>>,
    source: Option<Error>,
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text.clone().get())
    }
}

impl std::error::Error for Diagnostic {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.source
            .as_deref()
            .map(|source| source as &dyn std::error::Error)
    }
}

thread_local! {
    /// Only the thread that draws or prints shows texts.
    static LANGUAGE: Cell<Language> = const { Cell::new(Language::English) };
}

impl Language {
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::English => "en",
            Self::TraditionalChinese => "zh-TW",
        }
    }

    pub fn current() -> Self {
        LANGUAGE.get()
    }

    /// Changes what the texts of this thread are in.
    pub fn show(self) {
        LANGUAGE.set(self);
    }
}

/// An error with all its causes.
pub fn explain(error: &Error) -> String {
    let first: &(dyn std::error::Error + 'static) = error.as_ref();
    std::iter::successors(Some(first), |cause| cause.source())
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(": ")
}

pub trait LocalizedContext<T> {
    fn localized_context<S: Into<Cow<'static, str>>>(
        self,
        message: impl FnOnce() -> Translation<S>,
    ) -> Result<T>;
}

impl<T, E: Into<Error>> LocalizedContext<T> for std::result::Result<T, E> {
    fn localized_context<S: Into<Cow<'static, str>>>(
        self,
        message: impl FnOnce() -> Translation<S>,
    ) -> Result<T> {
        self.map_err(|source| message().caused_by(source).into())
    }
}

impl<T> LocalizedContext<T> for Option<T> {
    fn localized_context<S: Into<Cow<'static, str>>>(
        self,
        message: impl FnOnce() -> Translation<S>,
    ) -> Result<T> {
        self.ok_or_else(|| message().diagnostic().into())
    }
}

pub mod text {
    use super::Translation;
    use std::fmt::Display;

    macro_rules! strings {
        ($($key:ident => $en:literal, $zh:literal;)*) => {
            $(pub const $key: Translation<&'static str> = Translation {
                english: $en,
                traditional_chinese: $zh,
            };)*
        };
    }

    macro_rules! messages {
        ($($key:ident($($arg:ident),+) => $en:literal, $zh:literal;)*) => {
            $(pub fn $key($($arg: impl Display),+) -> Translation<String> {
                Translation {
                    english: format!($en, $($arg = $arg),+),
                    traditional_chinese: format!($zh, $($arg = $arg),+),
                }
            })*
        };
    }

    strings! {
        CONVERSATIONS => " Folders and conversations ", " 資料夾與對話 ";
        NO_CONVERSATIONS => "No conversations yet", "尚無對話";
        NO_MATCHES => "No matching conversations", "找不到符合的對話";
        TERMINAL_HINT => "Input goes to the terminal", "輸入會傳送到終端機";
        SEARCH_HINT => "Enter Apply  Esc Clear", "Enter 確定　Esc 清除";
        INPUT_HINT => "Enter Save  Esc Cancel", "Enter 儲存　Esc 取消";
        MENU_HINT => "Number Select  0/Esc Cancel", "數字 選擇　0／Esc 取消";
        VIEW_HINT => "↑↓ Move  Enter Select  r Refresh  Esc Back", "↑↓ 移動　Enter 選擇　r 更新　Esc 返回";
        LIST_HINT => "↑↓ Move  Enter Open  Space Menu  c New  / Search  gs Schedules  gu Usage  r Refresh", "↑↓ 移動  Enter 開啟  空白 選單  c 新建  / 搜尋  gs 排程  gu 額度  r 更新";
        TREE_HINT => "←→ Children  ", "←→ 子對話  ";
        GROUP_TREE_HINT => "←→ Group  ", "←→ 群組  ";
        SUBAGENT => "Subagent", "子代理";
        ORPHANED_RUN => "orphaned run record", "上層對話已不存在的執行紀錄";
        RUN_READ_ONLY => "Press Space to move this run record to Trash.", "按空白鍵可將這筆執行紀錄移至垃圾桶。";
        SUBAGENT_READ_ONLY => "Open the conversation above to resume. Press Space to move this subagent to Trash.", "請開啟上層對話以接續。按空白鍵可將此子代理移至垃圾桶。";
        NARROW_LIST_HINT => "Enter Open  Space Menu  / Find  gs Schedules  gu Usage  r Refresh", "Enter 開啟　空白 選單　/ 搜尋　gs 排程　gu 額度　r 更新";
        FOCUS_HINT => "F12 Back to list", "F12 回清單";
        FOOTER_HINT => "F12 Back to list  ? Shortcuts  < > Resize  m Manage  q Quit", "F12 回清單  ? 快捷鍵  < > 調欄寬  m 管理  q 離開";
        PAGE_FOOTER_HINT => "? Shortcuts  q Quit", "? 快捷鍵　q 離開";
        TEXT_FOOTER_HINT => "F12 Back to list  < > Resize  m Manage  q Quit", "F12 回清單  < > 調欄寬  m 管理  q 離開";
        SPACE_KEY => "Space", "空白";
        KEY_UP => "Move up in the list", "在清單向上移動";
        KEY_DOWN => "Move down in the list", "在清單向下移動";
        KEY_FIRST => "Jump to the first row", "跳到首列";
        KEY_LAST => "Jump to the last row", "跳到末列";
        KEY_HALF_DOWN => "Move down half a page", "向下移動半頁";
        KEY_HALF_UP => "Move up half a page", "向上移動半頁";
        KEY_SCROLL_DOWN => "Scroll the preview down one line", "向下捲動預覽一行";
        KEY_SCROLL_UP => "Scroll the preview up one line", "向上捲動預覽一行";
        KEY_ENTER => "Open, select, or confirm text", "開啟、選取，或確認輸入";
        KEY_MENU => "Open the row menu or expand or collapse more rows", "開啟該列選單，或展開、收起更多列";
        KEY_NEW => "Open the new-conversation menu", "開啟新對話選單";
        KEY_SEARCH => "Search titles and folders", "搜尋標題與資料夾";
        KEY_RELOAD => "Reload the list", "重新載入清單";
        KEY_SCHEDULES => "Open the schedules from the main list", "從主清單開啟排程";
        KEY_MANAGE => "Open Manage", "開啟管理";
        KEY_NUMBER => "Select a numbered menu option", "選擇數字選單項目";
        KEY_CANCEL => "Cancel a numbered menu or return to the main list", "取消數字選單或返回主清單";
        KEY_ESCAPE => "Cancel text entry or a menu, clear search, or go back", "取消輸入或選單、清除搜尋，或返回";
        KEY_FOCUS => "Return focus to the list", "將焦點移回清單";
        KEY_NARROW => "Narrow the list pane", "縮窄清單欄";
        KEY_WIDEN => "Widen the list pane", "加寬清單欄";
        KEY_BACKSPACE => "Delete the previous character while editing", "編輯時刪除前一個字元";
        KEY_DELETE => "Delete the next character in a text prompt", "在文字輸入欄刪除下一個字元";
        KEY_LEFT => "Collapse child conversations or go to the parent, or move the text cursor left", "收合子對話或移到上層對話，或將文字游標向左移";
        KEY_RIGHT => "Expand child conversations, or move the text cursor right", "展開子對話，或將文字游標向右移";
        KEY_HOME => "Move the text cursor to the beginning", "將文字游標移到開頭";
        KEY_END => "Move the text cursor to the end", "將文字游標移到結尾";
        KEY_QUIT => "Quit sheepdg", "離開 sheepdg";
        LANGUAGE_SWITCHED => "Switched to English", "已切換為繁體中文";
        HIDDEN_FOLDERS => " Hidden folders ", " 隱藏資料夾 ";
        NO_HIDDEN_FOLDERS => "No hidden folders", "沒有隱藏的資料夾";
        TRASH => " Trash · Date deleted ", " 垃圾桶 · 刪除日期 ";
        KEY_USAGE => "Open the subscription limits of Claude and Codex from the main list", "從主清單開啟 Claude 與 Codex 的使用額度";
        KEY_KEYS => "See or change the shortcuts", "查看或修改快捷鍵";
        KEY_COLLAPSE => "Collapse a group or child conversations, or go to the parent conversation", "收合群組或子對話，或移到上層對話";
        KEY_EXPAND => "Expand a group or child conversations", "展開群組或子對話";
        KEYS_TITLE => " Keyboard shortcuts (* changed) ", " 快捷鍵（* 已修改） ";
        KEYS_PAGE => "Keyboard shortcuts", "快捷鍵";
        KEY_PAGE_HINT => "↑↓ Move  Enter Change  R Restore all defaults  Esc Back", "↑↓ 移動　Enter 修改　R 全部還原預設　Esc 返回";
        KEY_CAPTURE_HINT => "Press the new key  Esc Cancel", "請按新的按鍵　Esc 取消";
        KEY_SECOND_HINT => "Enter Use this key  or press a second key for a sequence  Esc Cancel", "Enter 使用此鍵　或再按一鍵組成連續鍵　Esc 取消";
        KEY_MENU_TITLE => " Change shortcut ", " 修改快捷鍵 ";
        KEY_REPLACE => "Replace the key", "更換按鍵";
        KEY_ADD => "Add another key", "增加按鍵";
        KEY_RESTORE => "Restore this default", "還原此項預設";
        KEY_CONFLICT => " Shortcut conflict ", " 快捷鍵衝突 ";
        KEY_CHOOSE_ANOTHER => "Choose another key", "換一個按鍵";
        KEY_TAKE_OVER => "Move the key here", "把按鍵移到這裡";
        KEY_TAKE_LAST => "Move it here (unsets others)", "移到這裡（原功能可能沒有按鍵）";
        KEY_AMBIGUOUS => "Terminals cannot tell this key from Enter, Tab, Esc or Backspace. Press another.", "終端機無法分辨此鍵與 Enter、Tab、Esc 或 Backspace，請換一個。";
        KEY_NEEDS_MODIFIER => "This shortcut also works while typing. Use Ctrl or a function key.", "這個功能在輸入文字時也有效，請使用 Ctrl 組合鍵或 F 鍵。";
        KEY_UNSUPPORTED => "This key cannot be a shortcut. Press another.", "此鍵無法設為快捷鍵，請換一個。";
        KEY_FIXED => "Menus and text entry need this key, so it cannot be changed.", "選單和文字輸入需要此鍵，無法修改。";
        KEYS_SAVED => "Shortcuts saved", "已儲存快捷鍵";
        RESET_KEYS => " Restore all defaults ", " 全部還原預設 ";
        RESET_KEYS_NOTE => "Every shortcut returns to its default key.", "所有快捷鍵都會恢復成預設按鍵。";
        RESET_KEYS_CONFIRM => "Restore", "還原";
        KEEP_AWAKE_ON => "Stay awake while agents work: on", "執行中不要睡眠：開";
        KEEP_AWAKE_OFF => "Stay awake while agents work: off", "執行中不要睡眠：關";
        SETTINGS => " Settings ", " 設定 ";
        SETTINGS_HINT => "↑↓ Move  Enter Change  Esc Back", "↑↓ 移動　Enter 修改　Esc 返回";
        SETTING_LANGUAGE => "Language", "語言";
        USAGE_CORNER_ON => "Show usage corner: on", "顯示右下角額度：開";
        USAGE_CORNER_OFF => "Show usage corner: off", "顯示右下角額度：關";
        USAGE_CORNER_FIRST => "Usage corner line 1", "右下角第一行";
        USAGE_CORNER_SECOND => "Usage corner line 2", "右下角第二行";
        USAGE_CORNER_NONE => "none", "不顯示";
        USAGE_SHOWS_REMAINING => "Usage shows: remaining", "額度顯示：剩餘";
        USAGE_SHOWS_USED => "Usage shows: used", "額度顯示：已使用";
        USAGE_YELLOW_PERCENT => "Usage turns yellow at (% used)", "額度用到幾 % 變黃";
        USAGE_RED_PERCENT => "Usage turns red at (% used)", "額度用到幾 % 變紅";
        CLEANUP_IDLE_HOURS => "Close idle sessions after (hours)", "關閉閒置對話的時限（小時）";
        CLEANUP_LOW_MEMORY_MB => "Low memory threshold (MB)", "低記憶體門檻（MB）";
        CLEANUP_TRASH_DAYS => "Keep trash for (days)", "垃圾桶保留天數";
        CLEANUP_CODEX_DAYS => "Keep old Codex sessions for (days)", "舊 Codex 對話保留天數";
        SETTING_UNSET => "unset", "未設定";
        CLEAR_LOW_MEMORY => "Clear to use the idle time limit", "清空以使用閒置時限";
        INVALID_SETTING_NUMBER => "Enter a whole number within range", "請輸入範圍內的整數";
        INVALID_CLEANUP_TABLE => "Cleanup settings must be a TOML table", "清理設定必須是 TOML 表格";
        KEEP_AWAKE_FAILED => "Could not keep the computer awake", "無法讓電腦保持喚醒";
        CONFIRM_CLOSE_IDLE => " Close idle conversations ", " 關閉閒置對話 ";
        CLOSE_IDLE_NOTE => "Frees their memory. You can resume them later.\nTheir background commands stop.", "釋放記憶體，之後可以接續對話。\n對話中的背景指令會停止。";
        CLOSE => "Close", "關閉";
        NO_IDLE => "No other idle conversations", "沒有其他閒置對話";
        USAGE_LEFT_TITLE => " Usage limits: left ", " 使用額度：剩餘 ";
        USAGE_USED_TITLE => " Usage limits: used ", " 使用額度：已用 ";
        USAGE_HINT => "Enter/Space Switch left/used  r Refresh  Esc Back", "Enter／空白 切換剩餘／已用　r 更新　Esc 返回";
        NARROW_USAGE_KEY_HINT => "gu Usage  ", "gu 額度　";
        USAGE_MODE_REMAINING => "Left", "剩餘";
        USAGE_MODE_USED => "Used", "已用";
        USAGE_SHORT_SESSION => "Session", "階段";
        USAGE_SHORT_WEEK => "Week", "週";
        USAGE_LOCKED => "Locked", "無權限";
        USAGE_SESSION => "5 hours", "5 小時";
        USAGE_WEEK => "Week", "本週";
        USAGE_SEPARATE => "counted separately", "獨立計算";
        USAGE_LOADING => "Reading usage limits…", "正在讀取使用額度…";
        CODEX_RESET_TITLE => " Confirm Codex reset ", " 確認重置 Codex 額度 ";
        CODEX_RESET_WARNING => "Using a reset cannot be undone.", "使用後無法復原。";
        CODEX_RESET_CONFIRM => "Reset", "重置";
        SUBAGENT_TRASH_KEEPS_FILES => "This Trash entry can only be restored.", "此垃圾桶項目只能還原。";
        TRASH_KEEPS_FILES => "sheepdg cannot delete this agent's records.", "sheepdg 無法刪除此代理的紀錄。";
        CANNOT_DELETE => "sheepdg cannot delete this agent's conversations", "sheepdg 無法刪除此代理的對話";
        CANNOT_RESUME => "sheepdg cannot resume this agent's conversations", "sheepdg 無法繼續此代理的對話";
        CLAUDE_RESET_TITLE => " Claude Code limit reset ", " Claude Code 額度重置 ";
        CLAUDE_RESET_OPTION => "2  Open Claude Code's limit reset", "2  開啟 Claude Code 的額度重置";
        CLAUDE_RESET_WARNING => "Opens /limit-reset on the right. Depending on your plan, Claude Code may use a reset right away.", "將在右側開啟 /limit-reset。依你的方案，Claude Code 可能會立刻使用一次重置。";
        CLAUDE_RESET_CONFIRM => "Open", "開啟";
        USAGE_RESETTING => "Resetting…", "正在重置…";
        USAGE_RESET_DONE => "Limits reset.", "額度已重置。";
        USAGE_RESET_NOT_NEEDED => "Nothing to reset. No reset used.", "額度無需重置，未使用任何次數。";
        USAGE_RESET_NONE => "No resets left.", "已無重置次數。";
        USAGE_RESET_UNCONFIRMED => "Could not confirm. Trying again will not use a second reset.", "無法確認結果。再試一次不會多用一次重置。";
        USAGE_NO_AGENTS => "Neither Claude Code nor Codex is installed", "找不到 Claude Code 或 Codex";
        READ_USAGE => "Could not read the usage limits", "無法讀取使用額度";
        NO_USAGE => "No usage limits reported. Check that you are signed in with a subscription.", "沒有回報使用額度，請確認已用訂閱帳號登入。";
        SCHEDULES => " Schedules ", " 排程 ";
        NO_SCHEDULES => "No schedules found", "找不到排程";
        SCHEDULE_HINT => "↑↓ Move  Enter Actions  r Refresh  Esc Back", "↑↓ 移動　Enter 操作　r 更新　Esc 返回";
        SCHEDULE_DETAILS => " Schedule details ", " 排程詳情 ";
        SCHEDULE_RULE => "Rule", "規則";
        SCHEDULE_LAST_RUN => "Last run", "上次執行";
        SCHEDULE_NEXT_RUN => "Next run", "下次執行";
        SCHEDULE_FOLDER => "Working folder", "工作資料夾";
        SCHEDULE_ENABLED => "Enabled", "已啟用";
        SCHEDULE_PAUSED => "Paused", "已暫停";
        SCHEDULE_UNKNOWN => "Unknown", "未知";
        SCHEDULE_ACTIONS => " Schedule actions ", " 排程操作 ";
        SCHEDULE_PAUSE => "Pause schedule", "暫停排程";
        SCHEDULE_ENABLE => "Enable schedule", "啟用排程";
        SCHEDULE_RUNNING => "Running", "執行中";
        SCHEDULE_FAILED => "last run failed", "上次失敗";
        SCHEDULE_RUN => "Run now", "立即執行";
        SCHEDULE_VIEW_LOG => "View log", "查看紀錄";
        SCHEDULE_TIME => " Change time ", " 修改時間 ";
        SCHEDULE_TIME_NOTE => "Such as 07:30, 19:30 or Mon..Fri 09:00.\nEmpty restores the original.", "例如 07:30, 19:30 或 Mon..Fri 09:00。\n留空可還原。";
        SCHEDULE_OTHER_TRIGGERS => "This timer also starts by other rules, such as OnBootSec. Change its unit file instead", "這個計時器還有其他啟動條件（例如 OnBootSec），請直接修改它的設定檔";
        SCHEDULE_UNTIL_RESTART => "The timer is on only until the next restart, because its file has no [Install] section", "計時器只會啟用到下次開機，因為它的設定檔沒有 [Install] 區段";
        SCHEDULE_LOG => " Latest log ", " 最近紀錄 ";
        NO_SCHEDULE_LOG => "No log entries", "沒有紀錄";
        SCHEDULE_STARTED => "Started. Press r to refresh its status.", "已開始執行，按 r 更新狀態。";
        READ_SCHEDULES => "Could not read schedules", "無法讀取排程";
        LAUNCHD_TIME => "On macOS, change the time in the agent's plist file in ~/Library/LaunchAgents", "macOS 上請在 ~/Library/LaunchAgents 修改該排程的 plist 檔時間";
        CHANGE_SCHEDULE => "Could not change the systemd timer", "無法變更 systemd 計時器";
        NO_SYSTEMD => "systemd was not found", "找不到 systemd";
        SCHEDULE_UPDATED => "Schedule updated", "已更新排程";
        SCHEDULE_GONE => "The schedule no longer exists", "排程已不存在";
        EMPTY_TRASH => "Trash is empty", "垃圾桶是空的";
        UNKNOWN_DATE => "Unknown date", "日期不明";
        YOU => "You", "你";
        NO_PREVIEW => "No messages to preview", "沒有可預覽的訊息";
        SELECT_CONVERSATION => "Select a conversation to see recent messages", "選取對話查看最近訊息";
        PREVIEW_EARLIER => "Scroll up for earlier", "向上捲動看更早的內容";
        PREVIEW_START => "Start of conversation", "對話開頭";
        PREVIEW_EARLIER_SHORT => "↑", "↑";
        PREVIEW_START_SHORT => "⊤", "⊤";
        PREVIEW_TASK => "Task", "任務";
        PREVIEW => " Preview ", " 預覽 ";
        COLLAPSE => "  Show less", "  收起";
        CONNECT => "Connect to running session", "連接執行中的對話";
        RESUME => "Resume conversation", "繼續對話";
        CONVERSATION_MENU => " Conversation actions ", " 對話操作 ";
        SHELL => "Shell", "命令列";
        SHELL_MENU => " Terminal actions ", " 終端機操作 ";
        FOCUS_SHELL => "Focus terminal", "切換至終端機";
        CLOSE_SHELL => "Close terminal…", "關閉終端機…";
        CONFIRM_CLOSE_SHELL => " Confirm close terminal ", " 確認關閉終端機 ";
        CLOSE_SHELL_WARNING => "Running commands will stop", "執行中的指令將停止";
        SHELL_CLOSED => "Terminal closed", "終端機已關閉";
        MOVE_TO_TRASH => "Move to Trash", "移至垃圾桶";
        FOLDER_MENU => " Folder actions ", " 資料夾操作 ";
        GROUP_MENU => " Group actions ", " 群組操作 ";
        ADD_TO_GROUP => " Add to group… ", " 加入群組… ";
        REMOVE_FROM_GROUP => "Remove from this group", "從此群組移除";
        NEW_GROUP => " New group… ", " 新增群組… ";
        DISSOLVE_GROUP => "Dissolve group", "解散群組";
        CONFIRM_DISSOLVE_GROUP => " Confirm dissolve group ", " 確認解散群組 ";
        GROUP_NAME_HINT => "Enter a unique group name", "輸入未使用的群組名稱";
        GROUP_NAME_REQUIRED => "Enter a group name", "請輸入群組名稱";
        DUPLICATE_GROUP => "A group with that name already exists", "已有同名的群組";
        MISSING_GROUP => "Group not found", "找不到群組";
        PREVIOUS_GROUPS => "Previous groups…", "上一頁群組…";
        MORE_GROUPS => "More groups…", "下一頁群組…";
        NEW => "New conversation", "開新對話";
        UNPIN => "Unpin", "取消釘選";
        PIN => "Pin", "釘選";
        HIDE => "Hide", "隱藏";
        TRASH_MENU => " Trash actions ", " 垃圾桶操作 ";
        RESTORE => "Restore", "還原";
        PURGE => "Delete permanently…", "永久刪除…";
        CONFIRM_TRASH => " Confirm move to Trash ", " 確認移至垃圾桶 ";
        TRASH_WARNING => "You can restore it from Trash", "可從垃圾桶還原對話";
        CONFIRM_PURGE => " Confirm permanent deletion ", " 確認永久刪除 ";
        PURGE_RUN_WARNING => "This run record will be permanently deleted.", "這筆執行紀錄將永久刪除。";
        PURGE_WARNING => "History will be lost forever.\nCodex also deletes its child conversations.", "將刪除對話紀錄，無法還原。\nCodex 也會一併刪除其子對話。";
        CLOSE_WARNING => "The terminal will close first", "確認後會先關閉終端機";
        CONFIRM => "Confirm", "確認";
        MANAGE_MENU => " Manage ", " 管理 ";
        TRASH_PAGE => "Trash", "垃圾桶";
        OPEN_FOLDER => " Open a folder ", " 開啟資料夾 ";
        OPEN_FOLDER_HINT => "Enter the path to an existing folder", "輸入現有資料夾的路徑";
        BROWSER_HINT => "A Use current folder  Space/a Use selected  : Type path  Esc Close\nj/k/↑/↓ Move  l/→/Enter Open  h/←/Backspace Parent  gg/G Top/bottom\n/ Search  . Toggle hidden  ~ Home  Ctrl+d/Ctrl+u Half page", "A 使用目前資料夾　Space/a 使用所選　: 輸入路徑　Esc 關閉\nj/k/↑/↓ 移動　l/→/Enter 進入　h/←/Backspace 上層　gg/G 頂端／底端\n/ 搜尋　. 切換隱藏項目　~ 家目錄　Ctrl+d/Ctrl+u 翻半頁";
        BROWSER_SEARCH_KEYS => "Enter Jump to match  Esc Cancel", "Enter 跳至符合項目　Esc 取消";
        BROWSER_EMPTY => "No subdirectories", "沒有子資料夾";
        BROWSER_UNREADABLE => "Unable to read this folder", "無法讀取此資料夾";
        RENAME => " Rename ", " 改名 ";
        RENAME_HINT => "Clear to restore original title", "清空可恢復原本的標題";
        NEW_CONVERSATION => " New conversation ", " 開新對話 ";
        CANCEL => "Cancel", "取消";
        BASH => "bash", "bash";
        UNTITLED => "Untitled conversation", "未命名對話";
        WATCH => "Watching", "監看";
        WATCH_SIZE_REASON => "sized by the device using it", "尺寸跟隨操作中的裝置";
        INPUT => "Input", "輸入";
        CLOSED => "closed", "連線已關閉";
        USAGE => "Usage: sheepdg [--version | cleanup [--dry-run]]", "用法：sheepdg [--version | cleanup [--dry-run]]";
        CLEANUP_USAGE => "Usage: sheepdg cleanup [--dry-run]", "用法：sheepdg cleanup [--dry-run]";
        CLEANUP_HELP => "Settings in [cleanup]: idle_hours = 24, trash_days = 30, codex_days = 30\nlow_memory_mb = 1500 closes idle conversations only when memory is low", "設定 [cleanup]：idle_hours = 24、trash_days = 30、codex_days = 30\nlow_memory_mb = 1500：記憶體不足時才關閉閒置對話";
        LANGUAGE_HELP => "Set language = \"en\" (default) or \"zh-TW\" in config.toml.", "在 config.toml 設定 language = \"en\"（預設）或 \"zh-TW\"。";
        MISSING_CONVERSATION => "Conversation not found", "找不到這筆對話";
        ALREADY_TRASHED => "Conversation is already in Trash", "對話已在垃圾桶";
        PATH_REQUIRED => "Enter a folder path", "請輸入資料夾路徑";
        NOT_A_FOLDER => "The specified path is not a folder", "指定路徑不是資料夾";
        PINNED => "Folder pinned", "已釘選";
        UNPINNED => "Folder unpinned", "已取消釘選";
        HIDDEN => "Folder hidden", "已隱藏資料夾";
        UNHIDDEN => "Folder unhidden", "已取消隱藏";
        MOVED_TO_TRASH => "Moved to Trash", "已移至垃圾桶";
        RESTORED => "Conversation restored", "已還原對話";
        PURGED => "Conversation permanently deleted", "已永久刪除對話";
        INVALID_HOME => "Could not resolve an absolute home directory", "無法取得家目錄的絕對路徑";
        OPEN_STATE_LOCK => "Opening sheepdg state lock", "開啟 sheepdg 狀態鎖";
        LOCK_STATE => "Locking sheepdg state", "鎖定 sheepdg 狀態";
        SAVE_STATE => "Saving sheepdg state", "儲存 sheepdg 狀態";
        RUN_CONNECT => "Could not run hc connect", "無法執行 hc connect";
        STREAM_INTERRUPTED => "Herdr stream interrupted", "Herdr 串流中斷";
        CONNECTION_CLOSED => "Herdr connection closed", "Herdr 連線已關閉";
        INVALID_REPLY_ID => "Invalid Herdr reply ID", "Herdr 回應識別碼錯誤";
        MISSING_REPLY => "Missing Herdr reply", "缺少 Herdr 回應";
        FRAME_TOO_LARGE => "Herdr frame is too large", "Herdr 訊框過大";
        MISSING_ATTACH_REPLY => "Missing Herdr attach reply", "缺少 Herdr 連接回應";
        MISSING_STREAM_ID => "Missing stream ID", "缺少串流編號";
        INVALID_STREAM_ID => "Invalid stream ID", "無效的串流編號";
        WRITE_STREAM => "Could not write to the Herdr stream", "無法寫入 Herdr 串流";
        INVALID_TERMINAL_LIST => "Could not parse the Herdr terminal list", "無法解析 Herdr 終端機清單";
        CANNOT_LABEL => "Herdr cannot set a session label", "Herdr 無法設定對話標籤";
        CANNOT_KILL => "Herdr cannot close terminals", "Herdr 無法關閉終端機";
        MISSING_ADDRESS => "Herdr did not return an address for the new terminal", "Herdr 未回傳新終端機的位址";
        RUN_CODEX_DELETE => "Could not run codex delete", "無法執行 codex delete";
        NO_LONGER_TRASHED => "Conversation is no longer in Trash", "對話已不在垃圾桶";
        CONVERSATION_RUNNING => "Conversation is running. Refresh the list and confirm closing the terminal.", "對話正在執行，請更新清單後確認關閉終端機";
        HISTORY_CHANGED => "history.jsonl changed during cleanup. Try again.", "history.jsonl 已在清理期間變更，請重試";
        NO_CLEANUP => "Nothing to clean up", "沒有需要清理的項目";
    }

    messages! {
        key_taken(key) => "\"{key}\" is already used by:", "「{key}」已用於：";
        keys_rejected(names) => "These shortcuts are invalid and use their defaults: {names}", "以下快捷鍵設定無效，已改用預設：{names}";
        close_idle_count(count) => "{count} idle conversations", "{count} 個閒置對話";
        agent_unreadable(agent, error) => "Cannot read the conversations of {agent}: {error}", "無法讀取 {agent} 的對話：{error}";
        closed_idle(count) => "Closed {count} idle conversations", "已關閉 {count} 個閒置對話";
        systemd_failed(detail) => "systemd reported: {detail}", "systemd 回報：{detail}";
        launchctl_failed(detail) => "launchctl reported: {detail}", "launchctl 回報：{detail}";
        invalid_schedule_time(time) => "systemd does not accept the time \"{time}\"", "systemd 不接受時間「{time}」";
        usage_left(percent) => "{percent}% left", "剩餘 {percent}%";
        usage_used(percent) => "{percent}% used", "已用 {percent}%";
        usage_short_hours(hours) => "{hours}h", "{hours}小時";
        usage_hours(hours) => "{hours} hours", "{hours} 小時";
        usage_resets(at) => "resets {at}", "{at} 重置";
        resets_left(count) => "Resets left: {count}", "重置次數：{count}";
        use_reset(count) => "3  Use a reset ({count} left)", "3  使用一次重置（剩 {count} 次）";
        use_reset_expiry(count, at) => "3  Use a reset ({count} left, first expires {at})", "3  使用一次重置（剩 {count} 次，最早 {at} 到期）";
        more(count) => "  More… ({count})", "  更多…（{count}）";
        connect_failed(error) => "Connection failed: {error}", "無法連接：{error}";
        terminal_ended(reason) => "Terminal ended ({reason})", "終端機已結束（{reason}）";
        cli_error(error) => "sheepdg error: {error}", "sheepdg 發生錯誤：{error}";
        action_failed(error) => "Action failed: {error}", "操作失敗：{error}";
        refresh_failed(error) => "Could not refresh the list: {error}", "更新清單失敗：{error}";
        folder_unavailable(path) => "Folder does not exist or could not be opened: {path}", "資料夾不存在或無法開啟：{path}";
        read_path(path) => "Reading {path}", "讀取 {path}";
        parse_path(path) => "Parsing {path}", "解析 {path}";
        create_path(path) => "Creating {path}", "建立 {path}";
        save_config(path) => "Could not save the settings to {path}", "無法將設定儲存至 {path}";
        herdr_error(error) => "Herdr reported an error: {error}", "Herdr 回報錯誤 {error}";
        run_hc(verb) => "Could not run hc {verb}", "無法執行 hc {verb}";
        parse_hc_reply(verb) => "Could not parse the hc {verb} reply", "無法解析 hc {verb} 的回應";
        parse_terminal(address) => "Could not parse Herdr terminal {address}", "無法解析 Herdr 終端機 {address}";
        terminal_finished(name) => "Herdr terminal “{name}” has ended", "Herdr 終端機「{name}」已結束";
        name_unavailable(base) => "No Herdr terminal name is available for “{base}”", "Herdr 沒有可用的終端機名稱「{base}」";
        missing_folder(path) => "Folder does not exist: {path}", "資料夾不存在：{path}";
        hc_failed(verb, status, stderr) => "hc {verb} failed ({status}) {stderr}", "hc {verb} 執行失敗（{status}）{stderr}";
        remove_path(path) => "Could not remove {path}", "無法移除 {path}";
        open_path(path) => "Could not open {path}", "無法開啟 {path}";
        invalid_session_id(id) => "Invalid conversation ID: {id}", "無效的對話 ID：{id}";
        incognito(agent) => "Incognito {agent}", "無痕 {agent}";
        trashed(agent) => "{agent} conversation in Trash", "垃圾桶中的 {agent} 對話";
        expired(agent) => "expired {agent} conversation", "過期的 {agent} 對話";
        codex_delete_failed(status, stderr) => "codex delete failed ({status}) {stderr}", "codex delete 執行失敗（{status}）{stderr}";
        close_idle_failed(address, error) => "Could not close idle terminal {address}: {error}", "關閉閒置終端機 {address} 失敗：{error}";
        purge_failed(target, id, error) => "Could not permanently delete {target} {id}: {error}", "永久刪除{target} {id} 失敗：{error}";
        trashed_run(agent) => "trashed {agent} run record", "垃圾桶內的 {agent} 執行紀錄";
        run_exit_code(code) => "exit code {code}", "結束代碼 {code}";
        close_idle(address) => "Would close idle terminal {address}", "將關閉閒置終端機 {address}";
        close_idle_done(address) => "Closed idle terminal {address}", "已關閉閒置終端機 {address}";
        purge(target, id) => "Would permanently delete {target} {id}", "將永久刪除{target} {id}";
        purge_done(target, id) => "Permanently deleted {target} {id}", "已永久刪除{target} {id}";
        cleanup_failures(count) => "Cleanup failures: {count}", "{count} 個清理項目失敗";
    }
}
