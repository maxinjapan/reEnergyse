//! Persistent app config. A tiny JSON file in the platform's config dir
//! that remembers the last-opened library so the user doesn't have to
//! click "Open library" on every launch.
//!
//! macOS:   ~/Library/Application Support/reEnergyse/config.json
//! Linux:   ~/.config/reenergyse/config.json
//! Windows: %APPDATA%\reEnergyse\config.json

use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    /// Path of the library to auto-open on next launch.
    #[serde(default)]
    pub library_path: Option<PathBuf>,
    /// Recently-used libraries, most-recent-first. Lets the user
    /// switch between per-device libraries without re-picking the
    /// folder each time.
    #[serde(default)]
    pub recent_libraries: Vec<RecentLibrary>,
    /// Schema-migration counter. Bumped each time we ship a
    /// one-shot transformation of an on-disk field. `load()` runs
    /// migrations up to `CURRENT_SCHEMA` and rewrites the file. A
    /// missing field reads back as `0` (pre-migration), so older
    /// configs flow through every migration exactly once.
    #[serde(default)]
    pub schema_version: u32,
    /// Tablet connection preferences (Wi-Fi address, auto-connect).
    #[serde(default)]
    pub device: DeviceSettings,
}

/// How the app finds and connects to the tablet. USB
/// (`10.11.99.1`) is always tried first; `wifi_host` is the
/// fallback when the tablet isn't plugged in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceSettings {
    /// IP or hostname of the tablet on the local network. `None`
    /// disables Wi-Fi discovery. The tablet must have SSH over
    /// Wi-Fi enabled for this to work.
    #[serde(default)]
    pub wifi_host: Option<String>,
    /// Connect automatically (using the keychain password) when the
    /// tablet becomes reachable.
    #[serde(default = "default_true")]
    pub auto_connect: bool,
}

impl Default for DeviceSettings {
    fn default() -> Self {
        Self {
            wifi_host: None,
            auto_connect: true,
        }
    }
}

fn default_true() -> bool {
    true
}

/// Latest migration version recognised by this build. See
/// `migrate()` for the per-step transformations applied when a
/// config on disk lags behind.
const CURRENT_SCHEMA: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecentLibrary {
    pub path: PathBuf,
    /// Cached display name for the library (currently the directory's
    /// final path component). Re-derived on read; persisted so the
    /// switcher can show something even if the directory has moved.
    #[serde(default)]
    pub label: String,
    /// RFC3339 timestamp of the last time this library was opened.
    #[serde(default)]
    pub last_opened: String,
}

impl AppConfig {
    /// Insert `path` at the head of `recent_libraries`, dedupe-by-path,
    /// and trim to `MAX_RECENT`. Updates `library_path` to match.
    pub fn record_open(&mut self, path: PathBuf) {
        const MAX_RECENT: usize = 10;
        let label = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("library")
            .to_string();
        let now = time::OffsetDateTime::now_utc()
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap_or_default();

        self.recent_libraries.retain(|r| r.path != path);
        self.recent_libraries.insert(
            0,
            RecentLibrary {
                path: path.clone(),
                label,
                last_opened: now,
            },
        );
        self.recent_libraries.truncate(MAX_RECENT);
        self.library_path = Some(path);
    }
}

fn config_dir() -> Option<PathBuf> {
    directories::ProjectDirs::from("app", "reenergyse", "reEnergyse")
        .map(|d| d.config_dir().to_path_buf())
}

fn config_path() -> Option<PathBuf> {
    config_dir().map(|d| d.join("config.json"))
}

pub fn load() -> AppConfig {
    let Some(path) = config_path() else {
        return AppConfig::default();
    };
    let mut cfg: AppConfig = match fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_default(),
        Err(_) => return AppConfig::default(),
    };
    if migrate(&mut cfg) {
        // One-shot migration rewrote a field — persist so we don't
        // run the same step again on the next launch. Save errors
        // are non-fatal here: the migration ran in memory, the
        // user gets the new behaviour this session, and we'll
        // retry on next launch.
        let _ = save(&cfg);
    }
    cfg
}

/// Applies pending schema migrations to `cfg` in place. Returns
/// `true` if anything changed (so the caller can re-persist).
///
/// Migrations are append-only: bump `CURRENT_SCHEMA`, add a step
/// that reads `cfg.schema_version` and transforms forward by one,
/// and set `cfg.schema_version` to the new number at the end of
/// the step. Each step must be idempotent in case the prior
/// `save()` failed and we re-enter on the next launch.
fn migrate(cfg: &mut AppConfig) -> bool {
    let mut changed = false;

    // v0 → v1: originally rewrote the retired Ollama model setting.
    // OCR has since been removed, so the step only advances the
    // counter; it stays so future migrations keep their numbering.
    if cfg.schema_version < 1 {
        cfg.schema_version = 1;
        changed = true;
    }

    debug_assert!(cfg.schema_version <= CURRENT_SCHEMA);
    changed
}

pub fn save(cfg: &AppConfig) -> Result<(), std::io::Error> {
    let Some(dir) = config_dir() else {
        return Err(std::io::Error::other("no config dir on this platform"));
    };
    fs::create_dir_all(&dir)?;
    let path = dir.join("config.json");
    let bytes = serde_json::to_vec_pretty(cfg).map_err(|e| std::io::Error::other(e.to_string()))?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, &bytes)?;
    fs::rename(&tmp, &path)?;
    // Real secrets live in the keychain; this file only ever holds
    // library paths. Still: a hostile other-user account on a shared
    // box can otherwise see which library the user opened, so clamp to owner-only on POSIX. No-op
    // elsewhere (the cfg(unix) guard makes this compile on every
    // platform without conditional-compilation noise at the
    // call site).
    set_owner_only(&path);
    Ok(())
}

#[cfg(unix)]
fn set_owner_only(path: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    // Best-effort: a permissions error here doesn't invalidate the
    // write that already landed.
    if let Ok(meta) = fs::metadata(path) {
        let mut perms = meta.permissions();
        perms.set_mode(0o600);
        let _ = fs::set_permissions(path, perms);
    }
}

#[cfg(not(unix))]
fn set_owner_only(_path: &std::path::Path) {}
