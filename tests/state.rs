use std::{ffi::OsString, fs, path::PathBuf};

use sheepdg::{Agent, Config, Paths, SessionKey, Store};
use tempfile::{tempdir_in, TempDir};

fn sandbox() -> (TempDir, Paths) {
    let dir = tempdir_in(".").unwrap();
    let home = dir.path().canonicalize().unwrap();
    let paths = Paths::from_lookup(|name| match name {
        "HOME" => Some(home.clone().into_os_string()),
        _ => None,
    })
    .unwrap();
    (dir, paths)
}

fn key(agent: Agent) -> SessionKey {
    SessionKey {
        agent,
        id: "same-id".into(),
    }
}

#[test]
fn paths_follow_home_and_each_override() {
    let (_dir, paths) = sandbox();
    assert_eq!(paths.claude_home, paths.home.join(".claude"));
    assert_eq!(paths.codex_home, paths.home.join(".codex"));
    assert_eq!(paths.data_dir, paths.home.join(".local/share/sheepdg"));
    assert_eq!(
        paths.config_file,
        paths.home.join(".config/sheepdg/config.toml")
    );
    assert_eq!(
        paths.incognito_folder(),
        paths.home.join("Projects/chat/incognito")
    );
    let overrides = Paths::from_lookup(|name| {
        let path = match name {
            "HOME" => paths.home.clone(),
            "CLAUDE_CONFIG_DIR" => paths.home.join("workspace-claude"),
            "CODEX_HOME" => paths.home.join("workspace-codex"),
            "XDG_DATA_HOME" => paths.home.join("data"),
            "XDG_CONFIG_HOME" => paths.home.join("config"),
            _ => return None,
        };
        Some(path.into_os_string())
    })
    .unwrap();
    assert_eq!(overrides.claude_home, paths.home.join("workspace-claude"));
    assert_eq!(overrides.codex_home, paths.home.join("workspace-codex"));
    assert_eq!(overrides.data_dir, paths.home.join("data/sheepdg"));
    assert_eq!(
        overrides.config_file,
        paths.home.join("config/sheepdg/config.toml")
    );

    let relative = Paths::from_lookup(|name| match name {
        "HOME" => Some(paths.home.clone().into_os_string()),
        "XDG_DATA_HOME" => Some(OsString::from("relative")),
        "XDG_CONFIG_HOME" => Some(OsString::new()),
        _ => None,
    })
    .unwrap();
    assert_eq!(relative.data_dir, paths.data_dir);
    assert_eq!(relative.config_file, paths.config_file);
}

#[test]
fn missing_config_uses_defaults_and_toml_can_override_them() {
    let (_dir, paths) = sandbox();
    assert!(Config::load(&paths).unwrap().interactive_only);
    fs::create_dir_all(paths.config_file.parent().unwrap()).unwrap();
    fs::write(&paths.config_file, "interactive_only = false\n").unwrap();
    assert!(!Config::load(&paths).unwrap().interactive_only);
    fs::write(&paths.config_file, "interactive_only = 'wrong'\n").unwrap();
    assert!(Config::load(&paths).is_err());
}

#[test]
fn store_round_trips_all_fields_and_explicit_unpin() {
    let (_dir, paths) = sandbox();
    let store = Store::new(&paths);
    let chat = paths.home.join("Projects/chat");
    assert!(store.load().unwrap().pinned_folders.contains(&chat));
    assert!(!paths.data_dir.exists());
    let claude = key(Agent::Claude);
    let codex = key(Agent::Codex);
    let folder = paths.home.join("work");
    store
        .update(|state| {
            state.rename(&claude, Some("My title"));
            state.rename(&codex, Some("Other title"));
            assert!(!state.toggle_pin(chat.clone()));
            state.hidden_folders.insert(folder.clone());
            state.remember_folder(folder.clone());
            state.remember_folder(PathBuf::from("/elsewhere"));
            state.remember_folder(folder.clone());
            state.trash(&claude, 1234);
            Ok(())
        })
        .unwrap();

    let state = Store::new(&paths).load().unwrap();
    assert!(state.pinned_folders.is_empty());
    assert!(state.hidden_folders.contains(&folder));
    assert_eq!(
        state.recent_folders,
        [folder.clone(), PathBuf::from("/elsewhere")]
    );
    assert_eq!(state.rename_for(&claude), Some("My title"));
    assert_eq!(state.rename_for(&codex), Some("Other title"));
    assert_eq!(state.deleted_at(&claude), Some(1234));
    assert_eq!(state.deleted_at(&codex), None);

    store
        .update(|state| {
            state.restore(&claude);
            state.hidden_folders.remove(&folder);
            assert!(state.toggle_pin(folder.clone()));
            assert!(state.toggle_pin(chat.clone()));
            state.rename(&claude, None);
            Ok(())
        })
        .unwrap();
    let state = store.load().unwrap();
    assert_eq!(state.deleted_at(&claude), None);
    assert_eq!(state.rename_for(&claude), None);
    assert_eq!(state.rename_for(&codex), Some("Other title"));
    assert!(state.hidden_folders.is_empty());
    assert_eq!(state.pinned_folders, [folder, chat]);
}

#[test]
fn store_preserves_snapshot_on_failed_update_and_rejects_bad_data() {
    let (_dir, paths) = sandbox();
    let store = Store::new(&paths);
    store
        .update(|state| {
            state.trash(&key(Agent::Claude), 24);
            Ok(())
        })
        .unwrap();
    let path = paths.data_dir.join("state.json");
    let original = fs::read(&path).unwrap();
    let error = store
        .update::<()>(|state| {
            state.restore(&key(Agent::Claude));
            anyhow::bail!("cancel update")
        })
        .unwrap_err();
    assert_eq!(error.to_string(), "cancel update");
    assert_eq!(fs::read(&path).unwrap(), original);
    fs::write(&path, "truncated json").unwrap();
    assert!(store.update(|_| Ok(())).is_err());
    assert_eq!(fs::read_to_string(path).unwrap(), "truncated json");
}

#[test]
fn concurrent_updates_do_not_lose_renames() {
    let (_dir, paths) = sandbox();
    let store = Store::new(&paths);
    std::thread::scope(|threads| {
        for agent in [Agent::Claude, Agent::Codex] {
            let store = &store;
            threads.spawn(move || {
                store
                    .update(|state| {
                        state.rename(&key(agent), Some("Title"));
                        Ok(())
                    })
                    .unwrap();
            });
        }
    });
    let state = store.load().unwrap();
    assert_eq!(state.rename_for(&key(Agent::Claude)), Some("Title"));
    assert_eq!(state.rename_for(&key(Agent::Codex)), Some("Title"));
}

#[test]
fn obsolete_detach_preference_is_ignored() {
    let state: sheepdg::State = serde_json::from_str(r#"{"hide_detach_hint":true}"#).unwrap();
    assert_eq!(state, sheepdg::State::default());
    assert!(serde_json::to_value(state)
        .unwrap()
        .get("hide_detach_hint")
        .is_none());
}
