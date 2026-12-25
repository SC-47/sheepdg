//! English and Traditional Chinese strings owned by sheepdg.

use std::{borrow::Cow, fmt};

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
    pub fn get(self, language: Language) -> T {
        match language {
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
        f.write_str(&self.text.english)
    }
}

impl std::error::Error for Diagnostic {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.source
            .as_deref()
            .map(|source| source as &dyn std::error::Error)
    }
}

impl Language {
    pub fn error(self, error: &(dyn std::error::Error + 'static)) -> String {
        std::iter::successors(Some(error), |cause| cause.source())
            .map(|cause| {
                if let Some(diagnostic) = cause.downcast_ref::<Diagnostic>() {
                    diagnostic.text.clone().get(self).into_owned()
                } else if let Some(error) = cause.downcast_ref::<crate::hc::HcError>() {
                    error.message(self)
                } else {
                    cause.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join(": ")
    }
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
        FULL_TEXT => "Full text", "全文";
        TITLE_FOLDER => "Title / folder", "標題／資料夾";
        CONVERSATIONS => " Folders and conversations ", " 資料夾與對話 ";
        NO_CONVERSATIONS => "No conversations yet", "尚無對話";
        NO_MATCHES => "No matching conversations", "找不到符合的對話";
        TERMINAL_HINT => "Input goes to the terminal", "輸入會傳送到終端機";
        PREVIEW_HINT => "↑↓ Scroll  gg/G Top/bottom  Esc Back", "↑↓ 捲動　gg/G 頂端／底端　Esc 返回";
        SEARCH_HINT => "Enter Apply  Esc Clear  Ctrl+G Describe", "Enter 確定　Esc 清除　Ctrl+G 描述搜尋";
        INPUT_HINT => "Enter Save  Esc Cancel", "Enter 儲存　Esc 取消";
        MENU_HINT => "Number Select  0/Esc Cancel", "數字 選擇　0／Esc 取消";
        VIEW_HINT => "↑↓ Move  Enter Select  r Refresh  Esc Back", "↑↓ 移動　Enter 選擇　r 更新　Esc 返回";
        LIST_HINT => "↑↓ Move  Enter Open  Space Menu  c New  / Search  f Scope  gs Schedules  gu Usage  r Refresh", "↑↓ 移動  Enter 開啟  空白 選單  c 新建  / 搜尋  f 範圍  gs 排程  gu 額度  r 更新";
        TREE_HINT => "←→ Children  ", "←→ 子對話  ";
        SUBAGENT => "Subagent", "子代理";
        SUBAGENT_READ_ONLY => "Subagents are preview only. Open the conversation above it instead.", "子代理只能預覽，請改開上層對話。";
        NARROW_LIST_HINT => "Enter Open  Space Menu  / Find  gs Schedules  gu Usage", "Enter 開啟　空白 選單　/ 搜尋　gs 排程　gu 額度";
        FOCUS_HINT => "F12 Back to list", "F12 回清單";
        FOOTER_HINT => "F12 Back to list  ? Help  < > Resize  p Preview  m Manage  q Quit", "F12 回清單  ? 說明  < > 調欄寬  p 預覽  m 管理  q 離開";
        TEXT_FOOTER_HINT => "F12 Back to list  < > Resize  p Preview  m Manage  q Quit", "F12 回清單  < > 調欄寬  p 預覽  m 管理  q 離開";
        LIST_FOOTER_HINT => "F12 Back to list  ? Help  Ctrl+L Language  < > Resize  p View  m Manage  q Quit", "F12 回清單  ? 說明  Ctrl+L 語言  < > 調欄寬  p 預覽  m 管理  q 離開";
        HELP_TITLE => " Keyboard shortcuts ", " 鍵盤快捷鍵 ";
        HELP_CLOSE => "Close", "關閉";
        SPACE_KEY => "Space", "空白";
        KEY_UP => "Move up in the list or scroll up in the full-width preview or help", "在清單向上移動，或向上捲動全寬預覽與說明";
        KEY_DOWN => "Move down in the list or scroll down in the full-width preview or help", "在清單向下移動，或向下捲動全寬預覽與說明";
        KEY_FIRST => "Jump to the first row or the top of the full-width preview", "跳到首列或全寬預覽頂端";
        KEY_LAST => "Jump to the last row or the bottom of the full-width preview", "跳到末列或全寬預覽底端";
        KEY_HALF_DOWN => "Move or scroll down half a page", "向下移動或捲動半頁";
        KEY_HALF_UP => "Move or scroll up half a page", "向上移動或捲動半頁";
        KEY_SCROLL_DOWN => "Scroll the preview or help down one line", "向下捲動預覽或說明一行";
        KEY_SCROLL_UP => "Scroll the preview or help up one line", "向上捲動預覽或說明一行";
        KEY_NEXT => "Jump to the next search match, wrapping at the end", "跳到下一筆搜尋結果，到底後從頭繼續";
        KEY_PREVIOUS => "Jump to the previous search match, wrapping at the start", "跳到上一筆搜尋結果，到頂後從尾端繼續";
        KEY_ENTER => "Open, select, confirm text, or close the full-width preview", "開啟、選取、確認輸入，或關閉全寬預覽";
        KEY_MENU => "Open the row menu or expand or collapse more rows", "開啟該列選單，或展開、收起更多列";
        KEY_OPEN => "Open the selected conversation or focus the selected shell", "開啟所選對話或將焦點移至所選的命令列終端機";
        KEY_NEW => "Open the new-conversation menu", "開啟新對話選單";
        KEY_PREVIEW => "Toggle the full-width preview", "切換全寬預覽";
        KEY_SEARCH => "Search titles and folders, or full text when enabled", "搜尋標題與資料夾，或在啟用全文搜尋時搜尋全文";
        KEY_FULL_TEXT => "Toggle full-text search", "切換全文搜尋";
        KEY_REGEX => "Toggle regular expressions", "切換正規表示式";
        KEY_DESCRIBE => "Search by describing a conversation", "描述要找的對話";
        KEY_LANGUAGE => "Switch the interface language", "切換介面語言";
        KEY_RELOAD => "Reload the list", "重新載入清單";
        KEY_SCHEDULES => "Open Claude and Codex schedules from the main list", "從主清單開啟 Claude 與 Codex 排程";
        KEY_DELETE_SCHEDULE => "Open deletion confirmation for the selected schedule", "開啟所選排程的刪除確認";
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
        KEY_HELP => "Open or close this help", "開啟或關閉此說明";
        KEY_QUIT => "Quit sheepdg or close help", "離開 sheepdg 或關閉說明";
        LANGUAGE_SWITCHED => "Switched to English", "已切換為繁體中文";
        HIDDEN_FOLDERS => " Hidden folders ", " 隱藏資料夾 ";
        NO_HIDDEN_FOLDERS => "No hidden folders", "沒有隱藏的資料夾";
        TRASH => " Trash · Date deleted ", " 垃圾桶 · 刪除日期 ";
        KEY_USAGE => "Open the subscription limits of Claude and Codex from the main list", "從主清單開啟 Claude 與 Codex 的使用額度";
        KEY_KEYS => "Open the shortcut settings from the main list", "從主清單開啟快捷鍵設定";
        KEY_COLLAPSE => "Collapse child conversations or go to the parent", "收合子對話或移到上層對話";
        KEY_EXPAND => "Expand child conversations", "展開子對話";
        KEYS_TITLE => " Keyboard shortcuts (* changed) ", " 快捷鍵（* 已修改） ";
        KEYS_OPTION => "4  Keyboard shortcuts", "4  快捷鍵";
        KEY_PAGE_HINT => "↑↓ Move  Enter Change  R Restore all defaults  Esc Back", "↑↓ 移動　Enter 修改　R 全部還原預設　Esc 返回";
        KEY_CAPTURE_HINT => "Press the new key  Esc Cancel", "請按新的按鍵　Esc 取消";
        KEY_SECOND_HINT => "Enter Use this key  or press a second key for a sequence  Esc Cancel", "Enter 使用此鍵　或再按一鍵組成連續鍵　Esc 取消";
        KEY_MENU_TITLE => " Change shortcut ", " 修改快捷鍵 ";
        KEY_OPTIONS => "1  Replace the key\n2  Add another key\n3  Restore this default\n4  Restore all defaults", "1  更換按鍵\n2  增加按鍵\n3  還原此項預設\n4  全部還原預設";
        KEY_CONFLICT => " Shortcut conflict ", " 快捷鍵衝突 ";
        KEY_CHOOSE_ANOTHER => "1  Choose another key", "1  換一個按鍵";
        KEY_TAKE_OVER => "2  Move the key here", "2  把按鍵移到這裡";
        KEY_TAKE_LAST => "2  Move it here (unsets the other)", "2  移到這裡（原功能將沒有按鍵）";
        KEY_AMBIGUOUS => "Terminals cannot tell this key from Enter, Tab, Esc or Backspace. Press another.", "終端機無法分辨此鍵與 Enter、Tab、Esc 或 Backspace，請換一個。";
        KEY_NEEDS_MODIFIER => "This shortcut also works while typing. Use Ctrl or a function key.", "這個功能在輸入文字時也有效，請使用 Ctrl 組合鍵或 F 鍵。";
        KEY_UNSUPPORTED => "This key cannot be a shortcut. Press another.", "此鍵無法設為快捷鍵，請換一個。";
        KEYS_SAVED => "Shortcuts saved", "已儲存快捷鍵";
        RESET_KEYS => " Restore all defaults ", " 全部還原預設 ";
        RESET_KEYS_NOTE => "Every shortcut returns to its default key.", "所有快捷鍵都會恢復成預設按鍵。";
        RESET_KEYS_CONFIRM => "1  Restore", "1  還原";
        CLOSE_IDLE_OPTION => "5  Close idle conversations", "5  關閉閒置對話";
        KEEP_AWAKE_ON => "6  Stay awake while agents work: on", "6  執行中不要睡眠：開";
        KEEP_AWAKE_OFF => "6  Stay awake while agents work: off", "6  執行中不要睡眠：關";
        KEEP_AWAKE_FAILED => "Could not keep the computer awake", "無法讓電腦保持喚醒";
        CONFIRM_CLOSE_IDLE => " Close idle conversations ", " 關閉閒置對話 ";
        CLOSE_IDLE_NOTE => "Frees their memory. You can resume them later.\nTheir background commands stop.\n1  Close", "釋放記憶體，之後可以接續對話。\n對話中的背景指令會停止。\n1  關閉";
        NO_IDLE => "No other idle conversations", "沒有其他閒置對話";
        USAGE_LEFT_TITLE => " Usage limits: left ", " 使用額度：剩餘 ";
        USAGE_USED_TITLE => " Usage limits: used ", " 使用額度：已用 ";
        USAGE_HINT => "Enter/Space Switch left/used  r Refresh  Esc Back", "Enter／空白 切換剩餘／已用　r 更新　Esc 返回";
        USAGE_SESSION => "5 hours", "5 小時";
        USAGE_WEEK => "Week", "本週";
        USAGE_SEPARATE => "counted separately", "獨立計算";
        USAGE_LOADING => "Reading usage limits…", "正在讀取使用額度…";
        CODEX_RESET_TITLE => " Confirm Codex reset ", " 確認重置 Codex 額度 ";
        CODEX_RESET_WARNING => "Using a reset cannot be undone.", "使用後無法復原。";
        CODEX_RESET_CONFIRM => "1  Reset", "1  重置";
        CLAUDE_RESET_TITLE => " Claude Code limit reset ", " Claude Code 額度重置 ";
        CLAUDE_RESET_OPTION => "2  Open Claude Code's limit reset", "2  開啟 Claude Code 的額度重置";
        CLAUDE_RESET_WARNING => "Opens /limit-reset on the right. Depending on your plan, Claude Code may use a reset right away.", "將在右側開啟 /limit-reset。依你的方案，Claude Code 可能會立刻使用一次重置。";
        CLAUDE_RESET_CONFIRM => "1  Open", "1  開啟";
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
        SCHEDULE_RESTART => "Changes may require an app restart.", "變更可能需要重新啟動應用程式。";
        SCHEDULE_HINT => "↑↓ Move  Enter Actions  r Refresh  Esc Back", "↑↓ 移動　Enter 操作　r 更新　Esc 返回";
        SCHEDULE_FOOTER => "dd Delete  ? Help  q Quit", "dd 刪除　? 說明　q 離開";
        SCHEDULE_DETAILS => " Schedule details ", " 排程詳情 ";
        SCHEDULE_RULE => "Rule", "規則";
        SCHEDULE_LAST_RUN => "Last run", "上次執行";
        SCHEDULE_NEXT_RUN => "Next run", "下次執行";
        SCHEDULE_CWD => "Working folders", "工作資料夾";
        SCHEDULE_ENABLED => "Enabled", "已啟用";
        SCHEDULE_PAUSED => "Paused", "已暫停";
        SCHEDULE_UNKNOWN => "Unknown", "未知";
        SCHEDULE_ACTIONS => " Schedule actions ", " 排程操作 ";
        SCHEDULE_PAUSE_OPTION => "1  Pause schedule", "1  暫停排程";
        SCHEDULE_ENABLE_OPTION => "1  Enable schedule", "1  啟用排程";
        SCHEDULE_DELETE_OPTION => "2  Delete schedule", "2  刪除排程";
        CONFIRM_SCHEDULE_DELETE => " Confirm schedule deletion ", " 確認刪除排程 ";
        SYSTEM => "System", "系統";
        SCHEDULE_RUNNING => "Running", "執行中";
        SCHEDULE_FAILED => "last run failed", "上次失敗";
        SYSTEM_SCHEDULE_OPTIONS => "2  Run now\n3  Change time\n4  View log", "2  立即執行\n3  修改時間\n4  查看紀錄";
        SCHEDULE_TIME => " Change time ", " 修改時間 ";
        SCHEDULE_TIME_NOTE => "Such as 07:30 or Mon..Fri 09:00. Empty restores the original.", "例如 07:30 或 Mon..Fri 09:00。留空可還原。";
        SCHEDULE_LOG => " Latest log ", " 最近紀錄 ";
        NO_SCHEDULE_LOG => "No log entries", "沒有紀錄";
        SCHEDULE_STARTED => "Started. Press r to refresh its status.", "已開始執行，按 r 更新狀態。";
        SYSTEM_SCHEDULE_DELETE => "System timers cannot be deleted here. Pause them instead.", "系統計時器無法在這裡刪除，請改用暫停。";
        SCHEDULE_NOT_RUNNABLE => "Only system timers support this action", "只有系統計時器支援此操作";
        READ_SYSTEM_SCHEDULES => "Could not read systemd timers", "無法讀取 systemd 計時器";
        CHANGE_SYSTEM_SCHEDULE => "Could not change the systemd timer", "無法變更 systemd 計時器";
        NO_SYSTEMD => "systemd was not found", "找不到 systemd";
        SCHEDULE_UPDATED => "Schedule updated", "已更新排程";
        SCHEDULE_DELETED => "Schedule deleted", "已刪除排程";
        READ_CLAUDE_SCHEDULES => "Could not read Claude schedules", "無法讀取 Claude 排程";
        READ_CODEX_SCHEDULES => "Could not read Codex schedules", "無法讀取 Codex 排程";
        CHANGE_CLAUDE_SCHEDULE => "Could not change the Claude schedule", "無法變更 Claude 排程";
        CHANGE_CODEX_SCHEDULE => "Could not change the Codex schedule", "無法變更 Codex 排程";
        INVALID_CLAUDE_SCHEDULES => "Unrecognized Claude schedule file format", "無法辨識 Claude 排程檔案格式";
        UNKNOWN_SCHEDULE_STATUS => "The schedule status is unknown", "排程狀態未知";
        SCHEDULE_GONE => "The schedule no longer exists", "排程已不存在";
        AMBIGUOUS_SCHEDULE => "More than one schedule has this ID", "有多筆排程使用此 ID";
        SCHEDULE_CHANGED => "The schedule file changed. Refresh and try again.", "排程檔案已變更。請更新後再試。";
        SCHEDULE_NOT_TOGGLED => "The schedule is missing or has an unknown status", "排程不存在或狀態未知";
        EMPTY_TRASH => "Trash is empty", "垃圾桶是空的";
        UNKNOWN_DATE => "Unknown date", "日期不明";
        YOU => "You", "你";
        DESCRIPTION_EXPANDING => "Finding search phrases…", "正在產生搜尋片語…";
        DESCRIPTION_SEARCHING => "Searching local history…", "正在搜尋本機紀錄…";
        DESCRIPTION_RANKING => "Ranking matching conversations…", "正在排列符合的對話…";
        DESCRIPTION_REASON => "Why it matched", "符合原因";
        DESCRIPTION_CANCELED => "Search canceled", "已取消搜尋";
        DESCRIPTION_MISSING => "Claude CLI was not found in PATH", "在 PATH 中找不到 Claude CLI";
        DESCRIPTION_RUN => "Claude description search failed", "Claude 描述搜尋失敗";
        DESCRIPTION_TIMEOUT => "Claude description search timed out", "Claude 描述搜尋逾時";
        DESCRIPTION_INVALID => "Claude returned an invalid search response", "Claude 傳回無效的搜尋回應";
        DESCRIPTION_INPUT_HINT => "Enter Search  Esc Cancel", "Enter 搜尋　Esc 取消";
        DESCRIPTION_WORKING_HINT => "Esc Cancel search", "Esc 取消搜尋";
        REGEX_ON => "  [Ctrl+R Regex on]", "  [Ctrl+R 正規表示式開啟]";
        REGEX_OFF => "  [Ctrl+R Regex off]", "  [Ctrl+R 正規表示式關閉]";
        INVALID_REGEX => "Invalid regular expression", "無效的正規表示式";
        SEARCH_MATCH => "Search match", "搜尋命中";
        NO_PREVIEW => "No messages to preview", "沒有可預覽的訊息";
        SELECT_CONVERSATION => "Select a conversation to see recent messages", "選取對話查看最近訊息";
        PREVIEW => " Preview ", " 預覽 ";
        COLLAPSE => "  Show less", "  收起";
        CONNECT_OPTION => "1  Connect to running session", "1  連接執行中的對話";
        RESUME_OPTION => "1  Resume conversation", "1  繼續對話";
        CONVERSATION_MENU => " Conversation actions ", " 對話操作 ";
        SHELL => "Shell", "命令列";
        SHELL_MENU => " Shell actions ", " 命令列操作 ";
        FOCUS_SHELL_OPTION => "1  Focus terminal", "1  切換至終端機";
        CLOSE_SHELL_OPTION => "2  Close terminal…", "2  關閉終端機…";
        CONFIRM_CLOSE_SHELL => " Confirm close terminal ", " 確認關閉終端機 ";
        CLOSE_SHELL_WARNING => "Running commands will stop", "執行中的指令將停止";
        SHELL_CLOSED => "Terminal closed", "終端機已關閉";
        RENAME_OPTION => "2  Rename", "2  改名";
        TRASH_OPTION => "3  Move to Trash", "3  移至垃圾桶";
        PREVIEW_OPTION => "4  Preview", "4  預覽";
        CONVERSATION_MANAGE_OPTION => "5  Manage", "5  管理";
        FOLDER_MENU => " Folder actions ", " 資料夾操作 ";
        NEW_OPTION => "1  New conversation", "1  開新對話";
        UNPIN_OPTION => "2  Unpin", "2  取消釘選";
        PIN_OPTION => "2  Pin", "2  釘選";
        HIDE_OPTION => "3  Hide", "3  隱藏";
        FOLDER_MANAGE_OPTION => "4  Manage", "4  管理";
        TRASH_MENU => " Trash actions ", " 垃圾桶操作 ";
        RESTORE_OPTION => "1  Restore", "1  還原";
        PURGE_OPTION => "2  Delete permanently…", "2  永久刪除…";
        CONFIRM_TRASH => " Confirm move to Trash ", " 確認移至垃圾桶 ";
        TRASH_WARNING => "You can restore it from Trash", "可從垃圾桶還原對話";
        CONFIRM_PURGE => " Confirm permanent deletion ", " 確認永久刪除 ";
        PURGE_WARNING => "History will be lost forever", "將刪除對話紀錄，無法還原";
        CLOSE_WARNING => "The terminal will close first", "確認後會先關閉終端機";
        CONFIRM_OPTION => "1  Confirm", "1  確認";
        MANAGE_MENU => " Manage ", " 管理 ";
        ADD_FOLDER_OPTION => "1  Add folder", "1  新增資料夾";
        HIDDEN_FOLDERS_OPTION => "2  Hidden folders", "2  隱藏資料夾";
        OPEN_TRASH_OPTION => "3  Trash", "3  垃圾桶";
        ADD_FOLDER => " Add folder ", " 新增資料夾 ";
        ADD_FOLDER_HINT => "Enter the path to an existing folder", "輸入現有資料夾的路徑";
        BROWSER_HINT => "A Add current folder  Space/a Add selected  p/: Type path  Esc Close\nj/k/↑/↓ Move  l/→/Enter Open  h/←/Backspace Parent  gg/G Top/bottom\n/ Search  n/N Next/previous  . Toggle hidden  ~ Home  Ctrl+d/Ctrl+u Half page", "A 新增目前資料夾　Space/a 新增所選　p/: 輸入路徑　Esc 關閉\nj/k/↑/↓ 移動　l/→/Enter 進入　h/←/Backspace 上層　gg/G 頂端／底端\n/ 搜尋　n/N 下一筆／上一筆　. 切換隱藏項目　~ 家目錄　Ctrl+d/Ctrl+u 翻半頁";
        BROWSER_SEARCH_KEYS => "Enter Jump to match  Esc Cancel", "Enter 跳至符合項目　Esc 取消";
        BROWSER_EMPTY => "No subdirectories", "沒有子資料夾";
        BROWSER_UNREADABLE => "Unable to read this folder", "無法讀取此資料夾";
        RENAME => " Rename ", " 改名 ";
        RENAME_HINT => "Clear to restore original title", "清空可恢復原本的標題";
        NEW_CONVERSATION => " New conversation ", " 開新對話 ";
        CANCEL_OPTION => "0  Cancel", "0  取消";
        CLAUDE => "Claude", "Claude";
        CODEX => "Codex", "Codex";
        BASH => "bash", "bash";
        INCOGNITO_CLAUDE => "Incognito Claude", "無痕 Claude";
        INCOGNITO_CODEX => "Incognito Codex", "無痕 Codex";
        UNTITLED => "Untitled conversation", "未命名對話";
        GRID_TOO_LARGE => "Terminal grid is too large", "終端機畫面過大";
        REMOTE_FILE_LINK => "Cannot open a file link to a remote host", "無法開啟指向遠端主機的檔案連結";
        OBSERVE => "Watching", "監看";
        INPUT => "Input", "輸入";
        CLOSED => "closed", "連線已關閉";
        USAGE => "Usage: sheepdg [--version | cleanup [--dry-run]]", "用法：sheepdg [--version | cleanup [--dry-run]]";
        CLEANUP_USAGE => "Usage: sheepdg cleanup [--dry-run]", "用法：sheepdg cleanup [--dry-run]";
        CLEANUP_HELP => "Settings in [cleanup]: idle_hours = 24, trash_days = 30, codex_days = 30", "設定 [cleanup]：idle_hours = 24、trash_days = 30、codex_days = 30";
        LANGUAGE_HELP => "Set language = \"en\" (default) or \"zh-TW\" in config.toml.", "在 config.toml 設定 language = \"en\"（預設）或 \"zh-TW\"。";
        MISSING_CONVERSATION => "Conversation not found", "找不到這筆對話";
        ALREADY_TRASHED => "Conversation is already in Trash", "對話已在垃圾桶";
        INDEXING => "Reading full conversation text…", "正在讀取對話全文…";
        PATH_REQUIRED => "Enter a folder path", "請輸入資料夾路徑";
        NOT_A_FOLDER => "The specified path is not a folder", "指定路徑不是資料夾";
        INCOGNITO_FOLDER => "Incognito folders are excluded from the list", "無痕資料夾不會加入清單";
        PINNED => "Folder pinned", "已釘選";
        UNPINNED => "Folder unpinned", "已取消釘選";
        HIDDEN => "Folder hidden", "已隱藏資料夾";
        UNHIDDEN => "Folder unhidden", "已取消隱藏";
        MOVED_TO_TRASH => "Moved to Trash", "已移至垃圾桶";
        RESTORED => "Conversation restored", "已還原對話";
        PURGED => "Conversation permanently deleted", "已永久刪除對話";
        INVALID_HOME => "Could not resolve an absolute home directory", "無法取得家目錄的絕對路徑";
        MISSING_CONFIG_DIR => "Could not locate the user config directory", "找不到使用者設定目錄";
        MISSING_DATA_DIR => "Could not locate the user data directory", "找不到使用者資料目錄";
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
        UNSUPPORTED_RESIZE => "This version of Herdr does not support observer resize notifications", "此版本的 Herdr 不支援監看尺寸通知";
        WRITE_STREAM => "Could not write to the Herdr stream", "無法寫入 Herdr 串流";
        INVALID_GRID => "Invalid terminal size", "無效的終端機尺寸";
        INVALID_TERMINAL_LIST => "Could not parse the Herdr terminal list", "無法解析 Herdr 終端機清單";
        CANNOT_LABEL => "Herdr cannot set a session label", "Herdr 無法設定對話標籤";
        CANNOT_KILL => "Herdr cannot close terminals", "Herdr 無法關閉終端機";
        MISSING_ADDRESS => "Herdr did not return an address for the new terminal", "Herdr 未回傳新終端機的位址";
        RUN_CODEX_DELETE => "Could not run codex delete", "無法執行 codex delete";
        NO_LONGER_TRASHED => "Conversation is no longer in Trash", "對話已不在垃圾桶";
        CONVERSATION_RUNNING => "Conversation is running. Refresh the list and confirm closing the terminal.", "對話正在執行，請更新清單後確認關閉終端機";
        HISTORY_CHANGED => "history.jsonl changed during cleanup. Try again.", "history.jsonl 已在清理期間變更，請重試";
        TRASHED_CLAUDE => "Claude conversation in Trash", "垃圾桶中的 Claude 對話";
        TRASHED_CODEX => "Codex conversation in Trash", "垃圾桶中的 Codex 對話";
        EXPIRED_CODEX => "expired Codex conversation", "過期的 Codex 對話";
        NO_CLEANUP => "Nothing to clean up", "沒有需要清理的項目";
    }

    messages! {
        no_active_search(key) => "No active search. Press {key} to search.", "目前沒有搜尋。按 {key} 開始搜尋。";
        key_taken(key) => "\"{key}\" is already used by:", "「{key}」已用於：";
        keys_rejected(names) => "Using default shortcuts. Fix these in config.toml: {names}", "已改用預設快捷鍵，請修正 config.toml：{names}";
        close_idle_count(count) => "{count} idle conversations", "{count} 個閒置對話";
        closed_idle(count) => "Closed {count} idle conversations", "已關閉 {count} 個閒置對話";
        systemd_failed(detail) => "systemd reported: {detail}", "systemd 回報：{detail}";
        invalid_schedule_time(time) => "systemd does not accept the time \"{time}\"", "systemd 不接受時間「{time}」";
        usage_left(percent) => "{percent}% left", "剩 {percent}%";
        usage_used(percent) => "{percent}% used", "已用 {percent}%";
        usage_hours(hours) => "{hours} hours", "{hours} 小時";
        usage_resets(at) => "resets {at}", "{at} 重置";
        resets_left(count) => "Resets left: {count}", "重置次數：{count}";
        use_reset(count) => "1  Use a reset ({count} left)", "1  使用一次重置（剩 {count} 次）";
        use_reset_expiry(count, at) => "1  Use a reset ({count} left, first expires {at})", "1  使用一次重置（剩 {count} 次，最早 {at} 到期）";
        description_input(before, after) => "Describe a conversation › {before}▏{after}", "描述要找的對話 › {before}▏{after}";
        description_stage(stage, query) => "{stage}  {query}", "{stage}　{query}";
        description_results(query) => "Description search › {query}  [Esc Back]", "描述搜尋 › {query}　[Esc 返回]";
        description_exit(status, detail) => "Claude description search failed ({status}) {detail}", "Claude 描述搜尋失敗（{status}）{detail}";
        search(scope, query, cursor) => "Search ({scope}) › {query}{cursor}", "搜尋（{scope}） › {query}{cursor}";
        search_scope(scope) => "Search scope: {scope}", "搜尋範圍　{scope}";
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
        codex_delete_failed(status, stderr) => "codex delete failed ({status}) {stderr}", "codex delete 執行失敗（{status}）{stderr}";
        close_idle_failed(address, error) => "Could not close idle terminal {address}: {error}", "關閉閒置終端機 {address} 失敗：{error}";
        purge_failed(target, id, error) => "Could not permanently delete {target} {id}: {error}", "永久刪除{target} {id} 失敗：{error}";
        close_idle(address) => "Would close idle terminal {address}", "將關閉閒置終端機 {address}";
        close_idle_done(address) => "Closed idle terminal {address}", "已關閉閒置終端機 {address}";
        purge(target, id) => "Would permanently delete {target} {id}", "將永久刪除{target} {id}";
        purge_done(target, id) => "Permanently deleted {target} {id}", "已永久刪除{target} {id}";
        cleanup_failures(count) => "Cleanup failures: {count}", "{count} 個清理項目失敗";
    }
}
