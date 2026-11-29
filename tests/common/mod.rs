use std::path::Path;

use sheepdg::Paths;

pub fn cli_paths(home: &Path) -> Paths {
    if cfg!(target_os = "macos") {
        let app_support = home.join("Library").join("Application Support");
        Paths::new(home.to_path_buf(), &app_support, &app_support)
    } else {
        Paths::new(home.to_path_buf(), &home.join("config"), &home.join("data"))
    }
}
