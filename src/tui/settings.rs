use crossterm::event::KeyCode;
use ratatui::{layout::Rect, widgets::ListItem, Frame};

use super::{keys::Shortcut, menu::Menu, page::Page, Action, App};
use crate::{
    error::Result,
    i18n::{text, Language, Translation},
    settings::valid_usage_percent,
    Config, Paths, Setting,
};

pub(super) struct Settings;

impl Page for Settings {
    fn len(&self, _: &App) -> usize {
        10
    }

    fn key(&self, app: &mut App, shortcut: Shortcut, _: KeyCode) -> Option<Action> {
        if shortcut != Shortcut::Enter {
            return app.page_key(shortcut);
        }
        let setting = match app.page_row() {
            0 => Setting::Language(match Language::current() {
                Language::English => Language::TraditionalChinese,
                Language::TraditionalChinese => Language::English,
            }),
            1 => Setting::KeepAwake(!app.keep_awake),
            2 => Setting::UsageCorner(!app.usage_corner),
            3 => return Some(app.toggle_usage_mode()),
            row => {
                app.menu = Some(match row {
                    4 => percent(
                        text::USAGE_YELLOW_PERCENT,
                        app.usage_yellow_percent,
                        Setting::UsageYellowPercent,
                    ),
                    5 => percent(
                        text::USAGE_RED_PERCENT,
                        app.usage_red_percent,
                        Setting::UsageRedPercent,
                    ),
                    6 => number(
                        text::CLEANUP_IDLE_HOURS,
                        app.cleanup.idle_hours,
                        Setting::IdleHours,
                    ),
                    7 => Menu::new(text::CLEANUP_LOW_MEMORY_MB)
                        .note(text::CLEAR_LOW_MEMORY)
                        .input(
                            app.cleanup
                                .low_memory_mb
                                .map(|mb| mb.to_string())
                                .unwrap_or_default(),
                            |app, input| {
                                let input = input.trim();
                                if input.is_empty() {
                                    return Some(Action::SaveSetting(Setting::LowMemoryMb(None)));
                                }
                                let value = input
                                    .parse::<i64>()
                                    .ok()
                                    .and_then(|mb| u64::try_from(mb).ok());
                                checked(app, value.map(|mb| Setting::LowMemoryMb(Some(mb))))
                            },
                        ),
                    8 => number(
                        text::CLEANUP_TRASH_DAYS,
                        app.cleanup.trash_days,
                        Setting::TrashDays,
                    ),
                    9 => number(
                        text::CLEANUP_CODEX_DAYS,
                        app.cleanup.codex_days,
                        Setting::CodexDays,
                    ),
                    _ => return None,
                });
                return None;
            }
        };
        Some(Action::SaveSetting(setting))
    }

    fn hint(&self, _: &App) -> &'static str {
        text::SETTINGS_HINT.get()
    }

    fn draw(&self, app: &mut App, frame: &mut Frame<'_>, area: Rect) {
        let awake = if app.keep_awake {
            text::KEEP_AWAKE_ON
        } else {
            text::KEEP_AWAKE_OFF
        };
        let corner = if app.usage_corner {
            text::USAGE_CORNER_ON
        } else {
            text::USAGE_CORNER_OFF
        };
        let mode = if app.usage_shows_used() {
            text::USAGE_SHOWS_USED
        } else {
            text::USAGE_SHOWS_REMAINING
        };
        let label = |name: Translation<&str>, value: &str| format!("{}: {value}", name.get());
        let cleanup = app.cleanup;
        let memory = cleanup
            .low_memory_mb
            .map_or_else(|| text::SETTING_UNSET.get().to_owned(), |mb| mb.to_string());
        let items = [
            label(text::SETTING_LANGUAGE, Language::current().code()),
            awake.get().into(),
            corner.get().into(),
            mode.get().into(),
            label(
                text::USAGE_YELLOW_PERCENT,
                &app.usage_yellow_percent.to_string(),
            ),
            label(text::USAGE_RED_PERCENT, &app.usage_red_percent.to_string()),
            label(text::CLEANUP_IDLE_HOURS, &cleanup.idle_hours.to_string()),
            label(text::CLEANUP_LOW_MEMORY_MB, &memory),
            label(text::CLEANUP_TRASH_DAYS, &cleanup.trash_days.to_string()),
            label(text::CLEANUP_CODEX_DAYS, &cleanup.codex_days.to_string()),
        ]
        .into_iter()
        .map(ListItem::new)
        .collect();
        app.draw_page_list(frame, area, text::SETTINGS, items, "");
    }
}

impl App {
    pub fn save_setting(&mut self, paths: &Paths, setting: Setting) -> Result<()> {
        Config::save_setting(paths, setting)?;
        match setting {
            Setting::Language(language) => {
                language.show();
                self.status(text::LANGUAGE_SWITCHED.get().into());
            }
            Setting::KeepAwake(on) => self.keep_awake = on,
            Setting::UsageCorner(on) => self.set_usage_corner(paths, on),
            Setting::UsageYellowPercent(percent) => self.usage_yellow_percent = percent,
            Setting::UsageRedPercent(percent) => self.usage_red_percent = percent,
            Setting::IdleHours(hours) => self.cleanup.idle_hours = hours,
            Setting::LowMemoryMb(mb) => self.cleanup.low_memory_mb = mb,
            Setting::TrashDays(days) => self.cleanup.trash_days = days,
            Setting::CodexDays(days) => self.cleanup.codex_days = days,
        }
        Ok(())
    }
}

fn number(label: Translation<&'static str>, value: u32, setting: fn(u32) -> Setting) -> Menu {
    Menu::new(label).input(value.to_string(), move |app, input| {
        checked(app, input.trim().parse().ok().map(setting))
    })
}

fn percent(label: Translation<&'static str>, value: u8, setting: fn(u8) -> Setting) -> Menu {
    Menu::new(label).input(value.to_string(), move |app, input| {
        let value = input.trim().parse().ok().filter(valid_usage_percent);
        checked(app, value.map(setting))
    })
}

fn checked(app: &mut App, setting: Option<Setting>) -> Option<Action> {
    setting.map(Action::SaveSetting).or_else(|| {
        app.status(text::INVALID_SETTING_NUMBER.get().into());
        None
    })
}
