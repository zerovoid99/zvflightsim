//! Locating data files for both `cargo run` and packaged builds.

use std::path::{Path, PathBuf};

/// The `assets` directory, first match of: `$ZV_DATA_DIR`; next to the
/// executable (Windows/Linux archives); `../Resources/assets` (macOS app
/// bundle); `../share/zvflightsim/assets` (Linux FHS install); the working
/// directory; the source tree.
pub fn assets_dir() -> PathBuf {
    let exe_dir = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf));
    let candidates = [
        std::env::var_os("ZV_DATA_DIR").map(PathBuf::from),
        exe_dir.as_ref().map(|d| d.join("assets")),
        exe_dir.as_ref().map(|d| d.join("../Resources/assets")),
        exe_dir.as_ref().map(|d| d.join("../share/zvflightsim/assets")),
        Some(PathBuf::from("assets")),
        Some(Path::new(env!("CARGO_MANIFEST_DIR")).join("assets")),
    ];
    let dir = candidates
        .into_iter()
        .flatten()
        .find(|p| p.join("jsbsim").is_dir())
        .unwrap_or_else(|| PathBuf::from("assets"));
    // Absolute, because Bevy resolves relative asset paths against the
    // executable's directory rather than the working directory.
    std::path::absolute(&dir).unwrap_or(dir)
}

/// Per-user config directory (created on demand), e.g.
/// `~/Library/Application Support/lab.ZeroVoid.ZvFlightSim` on macOS and
/// `%APPDATA%\ZeroVoid\ZvFlightSim\config` on Windows.
pub fn config_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("ZV_CONFIG_DIR") {
        return PathBuf::from(dir);
    }
    directories::ProjectDirs::from("lab", "ZeroVoid", "ZvFlightSim")
        .map(|d| d.config_dir().to_path_buf())
        .unwrap_or_else(|| PathBuf::from("config"))
}

/// Per-user cache directory for downloaded data (terrain tiles, airport
/// database), e.g. `~/Library/Caches/lab.ZeroVoid.ZvFlightSim`.
pub fn cache_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("ZV_CACHE_DIR") {
        return PathBuf::from(dir);
    }
    directories::ProjectDirs::from("lab", "ZeroVoid", "ZvFlightSim")
        .map(|d| d.cache_dir().to_path_buf())
        .unwrap_or_else(|| PathBuf::from("cache"))
}
