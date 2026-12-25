use std::{fs, path::PathBuf};

use sheepdg::{Agent, Config, Paths, SessionKey, Store};
use tempfile::{tempdir_in, TempDir};

fn sandbox() -> (TempDir, Paths) {
    let dir = tempdir_in(".").unwrap();
    let home = dir.path().canonicalize().unwrap();
    let paths = Paths::new(home.clone(), &home, &home);
    (dir, paths)
}

fn key(agent: Agent) -> SessionKey {
    SessionKey {
        agent,
        id: "same-id".into(),
    }
}

#[test]
fn missing_config_uses_defaults_and_toml_can_override_them() {
    let (_dir, paths) = sandbox();
    assert_eq!(Config::load(&paths).unwrap().cleanup.trash_days, 30);
    fs::create_dir_all(paths.config_file.parent().unwrap()).unwrap();
    fs::write(&paths.config_file, "[cleanup]\ntrash_days = 9\n").unwrap();
    assert_eq!(Config::load(&paths).unwrap().cleanup.trash_days, 9);
    fs::write(&paths.config_file, "[cleanup]\ntrash_days = 'wrong'\n").unwrap();
    assert!(Config::load(&paths).is_err());
}

#[test]
fn store_round_trips_all_fields_and_explicit_unpin() {
    let (_dir, paths) = sandbox();
    let store = Store::new(&paths);
    let chat = paths.home.join("chat");
    assert!(store.load().unwrap().pinned_folders.is_empty());
    assert!(!paths.data_dir.exists());
    let claude = key(Agent::Claude);
    let codex = key(Agent::Codex);
    let folder = paths.home.join("work");
    store
        .update(|state| {
            state.rename(&claude, Some("My title"));
            state.rename(&codex, Some("Other title"));
            assert!(state.toggle_pin(chat.clone()));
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
            sheepdg::bail!("cancel update")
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
