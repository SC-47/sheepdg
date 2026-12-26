use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::{Action, App, Menu, Row};
use crate::{error::Result, i18n::text, Store};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct Group {
    pub name: String,
    pub folders: Vec<PathBuf>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub collapsed: bool,
}

#[derive(Debug, Eq, PartialEq)]
pub enum GroupAction {
    Create(String, PathBuf),
    Rename(String, String),
    Dissolve(String),
    Add(String, PathBuf),
    Remove(String, PathBuf),
    Collapse(String, bool),
}

impl GroupAction {
    pub fn save(self, store: &Store) -> Result<()> {
        store.update(|state| {
            let groups = &mut state.groups;
            let target = match &self {
                Self::Create(..) => None,
                Self::Rename(name, _)
                | Self::Dissolve(name)
                | Self::Add(name, _)
                | Self::Remove(name, _)
                | Self::Collapse(name, _) => Some(
                    groups
                        .iter()
                        .position(|group| group.name == *name)
                        .ok_or_else(|| text::MISSING_GROUP.diagnostic())?,
                ),
            };
            if let Self::Create(name, _) | Self::Rename(_, name) = &self {
                crate::ensure!(
                    !name.trim().is_empty(),
                    text::GROUP_NAME_REQUIRED.diagnostic()
                );
                crate::ensure!(
                    !groups
                        .iter()
                        .enumerate()
                        .any(|(i, group)| { Some(i) != target && group.name == name.trim() }),
                    text::DUPLICATE_GROUP.diagnostic()
                );
            }
            let index = target.unwrap_or_default();
            match self {
                Self::Create(name, folder) => groups.push(Group {
                    name: name.trim().into(),
                    folders: vec![folder],
                    collapsed: false,
                }),
                Self::Rename(_, name) => groups[index].name = name.trim().into(),
                Self::Dissolve(_) => {
                    groups.remove(index);
                }
                Self::Add(_, folder) => {
                    let folders = &mut groups[index].folders;
                    if !folders.contains(&folder) {
                        folders.push(folder);
                    }
                }
                Self::Remove(_, folder) => groups[index].folders.retain(|path| *path != folder),
                Self::Collapse(_, collapsed) => groups[index].collapsed = collapsed,
            }
            Ok(())
        })
    }
}

impl App {
    pub(super) fn push_user_groups<'a>(
        &'a self,
        rows: &mut Vec<Row<'a>>,
        folders: &[crate::FolderGroup<'a>],
    ) {
        for group in self.catalog.user_groups() {
            let members = || {
                group
                    .folders
                    .iter()
                    .filter_map(|path| folders.iter().find(|folder| folder.folder == path))
            };
            let searching = self.matcher.is_some();
            if searching && members().next().is_none() {
                continue;
            }
            let expanded = if searching {
                !self.collapsed_groups.contains(&group.name)
            } else {
                !group.collapsed
            };
            rows.push(Row::Group {
                name: &group.name,
                expanded,
            });
            if expanded {
                for folder in members() {
                    self.push_folder(rows, folder, Some(&group.name));
                }
            }
        }
    }

    pub(super) fn group_menu(&self, name: &str) -> Menu {
        let renamed = name.to_owned();
        let dissolved = name.to_owned();
        let confirm = Menu::new(text::CONFIRM_DISSOLVE_GROUP)
            .about(name)
            .option(text::CONFIRM.get(), move |_| {
                Some(Action::Group(GroupAction::Dissolve(dissolved)))
            });
        Menu::new(text::GROUP_MENU)
            .about(name)
            .option(text::RENAME.get().trim(), move |app| {
                app.open_menu(
                    Menu::new(text::RENAME)
                        .note(text::GROUP_NAME_HINT)
                        .input(renamed.clone(), move |_, name| {
                            Some(Action::Group(GroupAction::Rename(renamed, name)))
                        }),
                )
            })
            .option(text::DISSOLVE_GROUP.get(), move |app| {
                app.open_menu(confirm)
            })
    }

    pub(super) fn folder_group_options(
        &self,
        menu: Menu,
        folder: PathBuf,
        group: Option<&str>,
    ) -> Menu {
        let added = folder.clone();
        let menu = menu.option(text::ADD_TO_GROUP.get().trim(), move |app| {
            app.open_menu(app.add_to_group_menu(added, 0))
        });
        if let Some(group) = group {
            let group = group.to_owned();
            menu.option(text::REMOVE_FROM_GROUP.get(), move |_| {
                Some(Action::Group(GroupAction::Remove(group, folder)))
            })
        } else {
            menu
        }
    }

    fn add_to_group_menu(&self, folder: PathBuf, start: usize) -> Menu {
        let mut menu = Menu::new(text::ADD_TO_GROUP).about(&self.folder_name(&folder));
        let size = self.page_height.saturating_sub(5).clamp(1, 6);
        let mut groups = self
            .catalog
            .user_groups()
            .iter()
            .filter(|group| !group.folders.contains(&folder))
            .skip(start);
        for group in groups.by_ref().take(size) {
            let name = group.name.clone();
            let added = folder.clone();
            menu = menu.option(&group.name, move |_| {
                Some(Action::Group(GroupAction::Add(name, added)))
            });
        }
        let created = folder.clone();
        menu = menu.option(text::NEW_GROUP.get().trim(), move |app| {
            app.open_menu(
                Menu::new(text::NEW_GROUP)
                    .note(text::GROUP_NAME_HINT)
                    .input(String::new(), move |_, name| {
                        Some(Action::Group(GroupAction::Create(name, created)))
                    }),
            )
        });
        if start > 0 {
            let previous = folder.clone();
            menu = menu.option(text::PREVIOUS_GROUPS.get(), move |app| {
                app.open_menu(app.add_to_group_menu(previous, start.saturating_sub(size)))
            });
        }
        if groups.next().is_some() {
            menu = menu.option(text::MORE_GROUPS.get(), move |app| {
                app.open_menu(app.add_to_group_menu(folder, start + size))
            });
        }
        menu
    }

    pub(super) fn set_group_expanded(&mut self, open: bool) -> Option<Action> {
        let Row::Group { name, expanded } = self.selected()? else {
            return None;
        };
        if expanded == open {
            if open && self.rows().get(self.selected + 1).and_then(Row::group) == Some(name) {
                self.select(self.selected + 1);
            }
            return None;
        }
        let name = name.to_owned();
        if self.matcher.is_some() {
            if open {
                self.collapsed_groups.remove(&name);
            } else {
                self.collapsed_groups.insert(name);
            }
            return None;
        }
        Some(Action::Group(GroupAction::Collapse(name, !open)))
    }
}
