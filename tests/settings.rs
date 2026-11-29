use std::{fs, path::Path, process::Command};

use sheepdg::{Config, Language, Paths};

fn paths(home: &Path) -> Paths {
    Paths::from_lookup(|name| (name == "HOME").then(|| home.as_os_str().to_owned())).unwrap()
}

fn cli(home: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_sheepdg"))
        .env_clear()
        .env("HOME", home)
        .env("PATH", home)
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn language_defaults_to_english_and_accepts_only_the_documented_values() {
    let fixture = tempfile::tempdir_in(".").unwrap();
    let paths = paths(&fixture.path().canonicalize().unwrap());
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
fn cli_localizes_help_and_usage_errors() {
    let fixture = tempfile::tempdir_in(".").unwrap();
    let paths = paths(&fixture.path().canonicalize().unwrap());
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
            (&["--help"][..], "sheepdg [cleanup [--dry-run]]"),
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
