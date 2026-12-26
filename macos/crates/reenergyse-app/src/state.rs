use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use reenergyse_core::Library;
use reenergyse_device::ssh::SshDevice;
use reenergyse_device::DeviceInfo;
use reenergyse_sync::Cancel as SyncCancel;
use tokio::sync::{Mutex, RwLock};

use crate::config::DeviceSettings;

/// Shared application state. Held in `tauri::State<AppState>` and accessed
/// from async command handlers; we use tokio::Mutex everywhere so locks can
/// be held across .await points.
///
/// The `library` is held as `Arc<Library>` rather than `Library` directly
/// so command handlers can clone the Arc out of the mutex briefly and
/// then run long operations against `&*library` without keeping any other
/// command blocked. Library itself is `Sync`, so `&Library` is `Send` and
/// can cross `.await` points.
pub struct AppState {
    pub library: Mutex<Option<Arc<Library>>>,
    pub library_path: Mutex<Option<PathBuf>>,
    /// Path the user explicitly picked through `pick_library_directory`'s
    /// server-side OS folder picker but has not yet opened. Consumed
    /// one-shot by `open_library` so the backend can enforce the
    /// pick → open contract — a renderer-side XSS that calls
    /// `ipc.openLibrary("/tmp/foo")` without first going through the
    /// picker hits the allowlist gate and is rejected (issue #36).
    /// Cleared on consumption, on a subsequent pick that overwrites it,
    /// or on a successful `open_library` for any allowed source.
    pub pending_picked_path: Mutex<Option<PathBuf>>,
    pub device: Mutex<Option<Arc<SshDevice>>>,
    pub device_info: RwLock<Option<DeviceInfo>>,
    pub device_reachable: RwLock<bool>,
    /// Host the reachability watcher currently sees the tablet on
    /// (USB preferred over Wi-Fi). `None` when nothing answers.
    pub reachable_host: RwLock<Option<String>>,
    /// Host the live SSH session in `device` was opened against.
    pub connected_host: RwLock<Option<String>>,
    /// Cached copy of `AppConfig::device`, read by the watcher every
    /// tick without touching disk. Updated by `set_device_settings`.
    pub device_settings: RwLock<DeviceSettings>,
    /// Set by an explicit Disconnect (or a failed auto-connect) so the
    /// watcher doesn't immediately reconnect. Cleared once the tablet
    /// stops being reachable, i.e. after an unplug / Wi-Fi drop.
    pub auto_connect_suppressed: AtomicBool,
    /// Serialises connect attempts so a manual Connect and an
    /// auto-connect can't race each other into two sessions.
    pub connect_lock: Mutex<()>,
    /// Set to `true` at app exit. Long-lived background tasks (the
    /// reachability watcher, progress forwarders) consult this each
    /// loop and bail out cleanly instead of holding the `AppHandle`
    /// across the runtime's teardown.
    pub shutdown_requested: Arc<AtomicBool>,
    /// Cancellation handle for the currently-running sync, exposed
    /// through the `cancel_sync` Tauri command so the renderer's
    /// cancel button can trip it. A single long-lived handle is
    /// reset before each sync (Cancel::reset); this lets the
    /// renderer flip cancellation without race-prone token plumbing
    /// through `cancel_sync` → `state` → in-flight handler.
    pub sync_cancel: SyncCancel,
}

impl AppState {
    pub fn new() -> Self {
        Self {
            library: Mutex::new(None),
            library_path: Mutex::new(None),
            pending_picked_path: Mutex::new(None),
            device: Mutex::new(None),
            device_info: RwLock::new(None),
            device_reachable: RwLock::new(false),
            reachable_host: RwLock::new(None),
            connected_host: RwLock::new(None),
            device_settings: RwLock::new(crate::config::load().device),
            auto_connect_suppressed: AtomicBool::new(false),
            connect_lock: Mutex::new(()),
            shutdown_requested: Arc::new(AtomicBool::new(false)),
            sync_cancel: SyncCancel::default(),
        }
    }
}

impl Default for AppState {
    fn default() -> Self {
        Self::new()
    }
}

/// Default cross-platform library location: `<user docs>/reEnergyse` on
/// platforms that have a documents dir, falling back to `<home>/reEnergyse`.
pub fn default_library_dir() -> Option<PathBuf> {
    if let Some(dirs) = directories::UserDirs::new() {
        if let Some(docs) = dirs.document_dir() {
            return Some(docs.join("reEnergyse"));
        }
    }
    directories::BaseDirs::new().map(|b| b.home_dir().join("reEnergyse"))
}

pub const KEYRING_SERVICE: &str = "reEnergyse";
pub const KEYRING_DEVICE_USER: &str = "remarkable-usb-password";
