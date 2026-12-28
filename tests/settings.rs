mod common;

use std::{env, fs, path::PathBuf, process::Command};

use sheepdg::{Agent, Config, Language, Paths, Setting};

fn cli(home: &std::path::Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_sheepdg"))
        .env_clear()
        .env("HOME", home)
        .env("PATH", home)
        .env("XDG_CONFIG_HOME", home.join("config"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn paths_resolve_without_home_and_preserve_overrides() {
    // Run in a subprocess so other tests and the user's config are isolated.
    if let Some(mode) = env::var_os("SHEEPDG_TEST_PATHS") {
        let paths = Paths::from_env().unwrap();
        assert!(paths.home.is_absolute());
        let home = env::home_dir().unwrap();
        let (config, data) = match mode.to_str().unwrap() {
            "xdg" => (home.join("config"), home.join("data")),
            #[cfg(target_os = "macos")]
            "platform" => {
                let support = home.join("Library/Application Support");
                (support.clone(), support)
            }
            #[cfg(not(target_os = "macos"))]
            "fallback" | "platform" => (home.join(".config"), home.join(".local/share")),
            _ => unreachable!(),
        };
        assert_eq!(paths.home, home);
        let mut expected = Paths::new(home, &config, &data);
        if mode == "xdg" {
            let custom = expected.home.join("custom-claude");
            expected.set_agent_home(Agent::Claude, custom);
            expected.set_agent_home(Agent::Codex, PathBuf::from("custom-codex"));
        }
        assert_eq!(paths, expected);
        return;
    }

    let mut child = Command::new(env::current_exe().unwrap());
    child
        .args([
            "--exact",
            "paths_resolve_without_home_and_preserve_overrides",
        ])
        .env_remove("HOME")
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("XDG_DATA_HOME")
        .env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("CODEX_HOME")
        .env("SHEEPDG_TEST_PATHS", "platform");
    assert_child_passes(&mut child);

    #[cfg(target_os = "linux")]
    {
        let fixture = tempfile::tempdir_in(".").unwrap();
        let home = fixture.path().canonicalize().unwrap();
        child
            .env("HOME", &home)
            .env("SHEEPDG_TEST_PATHS", "xdg")
            .env("XDG_CONFIG_HOME", home.join("config"))
            .env("XDG_DATA_HOME", home.join("data"))
            .env("CLAUDE_CONFIG_DIR", home.join("custom-claude"))
            .env("CODEX_HOME", "custom-codex");
        assert_child_passes(&mut child);
        child
            .env("SHEEPDG_TEST_PATHS", "fallback")
            .env("XDG_CONFIG_HOME", "")
            .env("XDG_DATA_HOME", "relative")
            .env("CLAUDE_CONFIG_DIR", "")
            .env("CODEX_HOME", "");
        assert_child_passes(&mut child);
    }
}

fn assert_child_passes(child: &mut Command) {
    let output = child.output().unwrap();
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn language_defaults_to_english_and_accepts_only_the_documented_values() {
    let fixture = tempfile::tempdir_in(".").unwrap();
    let home = fixture.path().canonicalize().unwrap();
    let paths = Paths::new(home.clone(), &home, &home);
    assert_eq!(Config::load(&paths).unwrap().language, Language::English);
    fs::create_dir_all(paths.config_file.parent().unwrap()).unwrap();
    for (config, expected) in [
        ("interactive_only = false", Language::English),
        (r#"language = "en""#, Language::English),
        (r#"language = "zh-TW""#, Language::TraditionalChinese),
    ] {
        fs::write(&paths.config_file, config).unwrap();
        assert_eq!(Config::load(&paths).unwrap().language, expected);
    }
    fs::write(&paths.config_file, r#"language = "fr""#).unwrap();
    assert!(Config::load(&paths).is_err());
}

#[test]
fn usage_thresholds_default_load_and_save_as_top_level_percentages() {
    let fixture = tempfile::tempdir_in(".").unwrap();
    let home = fixture.path().canonicalize().unwrap();
    let paths = Paths::new(home.clone(), &home, &home);
    let thresholds = |config: Config| (config.usage_yellow_percent, config.usage_red_percent);
    assert_eq!(thresholds(Config::load(&paths).unwrap()), (75, 90));

    fs::create_dir_all(paths.config_file.parent().unwrap()).unwrap();
    fs::write(&paths.config_file, "[cleanup]\nidle_hours = 12\n").unwrap();
    assert_eq!(thresholds(Config::load(&paths).unwrap()), (75, 90));

    let contents =
        "usage_yellow_percent = 80 # warning\nusage_red_percent = 60\n\n[cleanup]\nidle_hours = 12\n";
    fs::write(&paths.config_file, contents).unwrap();
    assert_eq!(thresholds(Config::load(&paths).unwrap()), (80, 60));
    assert_eq!(fs::read_to_string(&paths.config_file).unwrap(), contents);

    Config::save_setting(&paths, Setting::UsageYellowPercent(1)).unwrap();
    Config::save_setting(&paths, Setting::UsageRedPercent(100)).unwrap();
    let config = Config::load(&paths).unwrap();
    assert_eq!(config.cleanup.idle_hours, 12);
    assert_eq!(thresholds(config), (1, 100));
    let saved = fs::read_to_string(&paths.config_file).unwrap();
    assert!(saved.contains("usage_yellow_percent = 1 # warning"));
    assert!(saved.contains("usage_red_percent = 100"));
    assert!(Config::save_setting(&paths, Setting::UsageYellowPercent(0)).is_err());
    assert!(Config::save_setting(&paths, Setting::UsageRedPercent(101)).is_err());
    assert_eq!(fs::read_to_string(&paths.config_file).unwrap(), saved);

    for key in ["usage_yellow_percent", "usage_red_percent"] {
        for invalid in [-1, 0, 101] {
            fs::write(&paths.config_file, format!("{key} = {invalid}")).unwrap();
            assert!(Config::load(&paths).is_err(), "{key} = {invalid}");
        }
    }
}

#[test]
fn saving_language_creates_missing_config() {
    let fixture = tempfile::tempdir_in(".").unwrap();
    let home = fixture.path().canonicalize().unwrap();
    let paths = Paths::new(home.clone(), &home, &home);

    Config::save_language(&paths, Language::TraditionalChinese).unwrap();

    assert_eq!(
        Config::load(&paths).unwrap(),
        Config {
            language: Language::TraditionalChinese,
            ..Config::default()
        }
    );
}

#[test]
fn saving_language_preserves_existing_settings() {
    let fixture = tempfile::tempdir_in(".").unwrap();
    let home = fixture.path().canonicalize().unwrap();
    let paths = Paths::new(home.clone(), &home, &home);
    let contents = r#"
interactive_only = false
unknown = ["keep", "me"]

[cleanup]
idle_hours = 12
trash_days = 9
codex_days = 14
"#;
    let mut expected: toml::Table = toml::from_str(contents).unwrap();
    fs::create_dir_all(paths.config_file.parent().unwrap()).unwrap();
    fs::write(&paths.config_file, contents).unwrap();

    for (language, code) in [
        (Language::TraditionalChinese, "zh-TW"),
        (Language::English, "en"),
    ] {
        Config::save_language(&paths, language).unwrap();
        expected.insert("language".into(), code.into());
        let saved = fs::read_to_string(&paths.config_file).unwrap();
        assert_eq!(toml::from_str::<toml::Table>(&saved).unwrap(), expected);
        assert_eq!(Config::load(&paths).unwrap().language, language);
    }
}

#[test]
fn cli_localizes_help_and_usage_errors() {
    let fixture = tempfile::tempdir_in(".").unwrap();
    let paths = common::cli_paths(&fixture.path().canonicalize().unwrap());
    fs::create_dir_all(paths.config_file.parent().unwrap()).unwrap();
    for (config, usage, cleanup_help, error, hc_error) in [
        (
            "",
            "Usage:",
            "Settings in [cleanup]:",
            "sheepdg error:",
            "Could not run hc ls",
        ),
        (
            r#"language = "zh-TW""#,
            "用法：",
            "設定 [cleanup]：",
            "sheepdg 發生錯誤：",
            "無法執行 hc ls",
        ),
    ] {
        fs::write(&paths.config_file, config).unwrap();
        for (args, command) in [
            (&["--help"][..], "sheepdg [--version | cleanup [--dry-run]]"),
            (&["cleanup", "-h"][..], "sheepdg cleanup [--dry-run]"),
        ] {
            let output = cli(&paths.home, args);
            assert!(output.status.success());
            let help = String::from_utf8(output.stdout).unwrap();
            assert!(help.starts_with(usage));
            assert!(help.contains(command));
            if args[0] == "cleanup" {
                assert!(help.contains(cleanup_help));
            }
        }
        for flag in ["--version", "-V"] {
            let output = cli(&paths.home, &[flag]);
            assert!(output.status.success());
            assert_eq!(
                String::from_utf8(output.stdout).unwrap(),
                format!("sheepdg {}\n", env!("CARGO_PKG_VERSION"))
            );
        }
        let output = cli(&paths.home, &["cleanup", "--invalid"]);
        assert!(!output.status.success());
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(stderr.starts_with(error));
        assert!(stderr.contains(usage));

        let output = cli(&paths.home, &["cleanup", "--dry-run"]);
        assert!(!output.status.success());
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(stderr.starts_with(error));
        assert!(stderr.contains(hc_error));
    }
}

#[test]
fn saving_shortcuts_keeps_other_settings_and_reset_removes_the_table() {
    let dir = tempfile::tempdir_in(".").unwrap();
    let home = dir.path().canonicalize().unwrap();
    let paths = sheepdg::Paths::new(home.clone(), &home, &home);
    std::fs::create_dir_all(paths.config_file.parent().unwrap()).unwrap();
    std::fs::write(
        &paths.config_file,
        "language = \"zh-TW\"\n[cleanup]\nidle_hours = 3\n",
    )
    .unwrap();
    let keys = [("search".to_owned(), vec!["ctrl+f".to_owned()])].into();
    sheepdg::Config::save_keys(&paths, &keys).unwrap();
    let config = sheepdg::Config::load(&paths).unwrap();
    assert_eq!(config.keys, keys);
    assert_eq!(config.cleanup.idle_hours, 3);
    assert_eq!(config.language, sheepdg::Language::TraditionalChinese);
    sheepdg::Config::save_keys(&paths, &Default::default()).unwrap();
    assert!(!std::fs::read_to_string(&paths.config_file)
        .unwrap()
        .contains("keys"));
}
