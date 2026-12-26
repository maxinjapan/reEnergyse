use std::sync::atomic::Ordering;
use std::sync::Arc;

use reenergyse_core::ArchiveReason;
use reenergyse_device::known_hosts::KnownHosts;
use reenergyse_device::ssh::{is_reachable, SshConfig, SshDevice, DEFAULT_HOST, DEFAULT_PORT};
use reenergyse_device::{Device, DeviceInfo};
use secrecy::SecretString;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::config::{self, DeviceSettings};
use crate::keychain;
use crate::state::{AppState, KEYRING_DEVICE_USER};
use crate::util::{err, lib_arc, IpcSecret};

/// USB-ethernet address the tablet always answers on when plugged in.
/// Tried before the configured Wi-Fi host.
const USB_HOST: &str = DEFAULT_HOST;

/// Consecutive failed probes of the connected host before the session
/// is dropped. One miss is tolerated so a single slow Wi-Fi probe
/// (800 ms timeout) doesn't tear down a healthy connection.
const MISSES_BEFORE_DROP: u32 = 2;

fn endpoint(host: &str) -> String {
    format!("{host}:{DEFAULT_PORT}")
}

fn transport(host: &str) -> &'static str {
    if host == USB_HOST {
        "usb"
    } else {
        "wifi"
    }
}

#[derive(Serialize)]
pub struct DeviceState {
    pub reachable: bool,
    pub connected: bool,
    pub info: Option<DeviceInfo>,
    /// True if a password is stored in the OS keychain — the UI uses this
    /// to decide whether to show a password prompt or just a Connect button.
    pub has_stored_password: bool,
    /// True if the host-key TOFU store has a pinned fingerprint for the
    /// USB or Wi-Fi endpoint. Drives the "Forget host key" affordance
    /// in the StatusPill popover — without this the user can only clear
    /// a stale pin by editing `known_hosts.json` by hand.
    pub has_recorded_host_key: bool,
    /// `"usb"` / `"wifi"`: how the tablet is currently reachable.
    pub reachable_via: Option<&'static str>,
    /// `"usb"` / `"wifi"` for the live session; `None` when not connected.
    pub connected_via: Option<&'static str>,
    /// Address shown in the popover: the live session's host, else the
    /// reachable one, else the USB address.
    pub endpoint: String,
    pub wifi_host: Option<String>,
    pub auto_connect: bool,
}

/// Resolve the per-user known-hosts store for SSH host-key pinning.
/// Falls back to a cwd-relative path if the OS doesn't expose a
/// config directory — the file then lives next to the binary, which
/// is functional but not pretty (and very unusual in practice; every
/// platform we support exposes a config dir).
fn known_hosts_for_app() -> KnownHosts {
    let dir = directories::ProjectDirs::from("app", "reenergyse", "reEnergyse")
        .map(|d| d.config_dir().to_path_buf())
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    KnownHosts::new(dir.join("known_hosts.json"))
}

/// Endpoints whose pins belong to "the tablet": USB plus the
/// configured Wi-Fi host, if any.
fn tablet_endpoints(settings: &DeviceSettings) -> Vec<String> {
    let mut v = vec![endpoint(USB_HOST)];
    if let Some(h) = &settings.wifi_host {
        v.push(endpoint(h));
    }
    v
}

#[tauri::command]
pub async fn device_state(state: State<'_, AppState>) -> Result<DeviceState, String> {
    let settings = state.device_settings.read().await.clone();
    let reachable_host = state.reachable_host.read().await.clone();
    let connected_host = state.connected_host.read().await.clone();
    // A missing or unreadable known_hosts file is reported as "no
    // recorded fingerprint" — the UI will simply hide the Forget
    // affordance, which is the right post-state either way.
    let kh = known_hosts_for_app();
    let has_recorded_host_key = tablet_endpoints(&settings)
        .iter()
        .any(|e| kh.lookup(e).ok().flatten().is_some());
    let shown_host = connected_host
        .clone()
        .or_else(|| reachable_host.clone())
        .unwrap_or_else(|| USB_HOST.to_string());
    Ok(DeviceState {
        reachable: *state.device_reachable.read().await,
        connected: state.device.lock().await.is_some(),
        info: state.device_info.read().await.clone(),
        has_stored_password: keychain::slot_has_value(KEYRING_DEVICE_USER),
        has_recorded_host_key,
        reachable_via: reachable_host.as_deref().map(transport),
        connected_via: connected_host.as_deref().map(transport),
        endpoint: shown_host,
        wifi_host: settings.wifi_host,
        auto_connect: settings.auto_connect,
    })
}

/// Clear the pinned host-key fingerprints for the tablet (USB and
/// Wi-Fi endpoints). The next connect will re-record under TOFU.
/// Both are cleared together because the Wi-Fi pin is seeded from the
/// USB one (see `seed_wifi_pin`); after a factory reset both are stale.
///
/// Returns `true` when an entry was removed and `false` when none
/// existed — both outcomes leave the UI in the same desired state
/// ("no pinned key"), so the renderer treats both as success and
/// just refreshes `device_state` to hide the button.
#[tauri::command]
pub async fn forget_device_host_key(state: State<'_, AppState>) -> Result<bool, String> {
    let settings = state.device_settings.read().await.clone();
    let kh = known_hosts_for_app();
    let mut removed = false;
    for e in tablet_endpoints(&settings) {
        removed |= kh.forget(&e).map_err(err)?;
    }
    Ok(removed)
}

/// Validate a user-entered Wi-Fi address: trimmed hostname or IPv4,
/// empty meaning "no Wi-Fi". IPv6 literals are refused because the
/// probe and SSH layers format endpoints as `host:port`.
fn normalize_wifi_host(raw: Option<String>) -> Result<Option<String>, String> {
    let Some(h) = raw.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    if h.len() > 253
        || !h
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
    {
        return Err(format!("\"{h}\" is not a valid IP address or hostname"));
    }
    if h == USB_HOST {
        return Err(format!("{USB_HOST} is the USB address; it is always tried"));
    }
    Ok(Some(h))
}

/// Save the Wi-Fi address and auto-connect preference. Takes effect on
/// the watcher's next tick.
#[tauri::command]
pub async fn set_device_settings(
    wifi_host: Option<String>,
    auto_connect: bool,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let settings = DeviceSettings {
        wifi_host: normalize_wifi_host(wifi_host)?,
        auto_connect,
    };
    let mut cfg = config::load();
    cfg.device = settings.clone();
    config::save(&cfg).map_err(err)?;
    *state.device_settings.write().await = settings;
    Ok(())
}

/// The tablet presents the same SSH host key on every interface. If it
/// was already pinned over USB (a cable is hard to spoof), pin the
/// Wi-Fi endpoint to that key too, so the first Wi-Fi connect is
/// verified rather than trusting whatever answers at that address.
fn seed_wifi_pin(kh: &KnownHosts, host: &str) {
    let wifi = endpoint(host);
    if matches!(kh.lookup(&wifi), Ok(Some(_))) {
        return;
    }
    if let Ok(Some(fp)) = kh.lookup(&endpoint(USB_HOST)) {
        if let Err(e) = kh.record(&wifi, &fp) {
            tracing::warn!(endpoint = %wifi, "could not seed Wi-Fi host-key pin: {e}");
        }
    }
}

/// Open an SSH session to `host`, ping it and install it as the app's
/// live device. Shared by `connect_device` and the watcher's
/// auto-connect; callers hold `AppState::connect_lock`.
async fn open_session(
    app: &AppHandle,
    state: &AppState,
    host: &str,
    secret: SecretString,
) -> Result<DeviceInfo, String> {
    let kh = known_hosts_for_app();
    if host != USB_HOST {
        seed_wifi_pin(&kh, host);
    }
    let cfg = SshConfig {
        host: host.to_string(),
        ..SshConfig::default()
    };
    let dev = SshDevice::connect(cfg, secret, kh).await.map_err(err)?;
    let info = dev.ping().await.map_err(err)?;

    // Surface any one-shot warnings the connect path collected.
    // Today the only case is "TOFU host-key write failed" — see
    // `SshDevice::take_pending_warning`. The connection is fine to
    // use; the warning tells the user that subsequent reconnects
    // won't have a pinned fingerprint to compare against until
    // they fix the underlying FS / permissions issue.
    if let Some(msg) = dev.take_pending_warning() {
        tracing::warn!("device pending warning: {msg}");
        let _ = app.emit("host-key:warning", msg);
    }

    *state.device.lock().await = Some(Arc::new(dev));
    *state.device_info.write().await = Some(info.clone());
    *state.connected_host.write().await = Some(host.to_string());
    tracing::info!(host, via = transport(host), "connected to tablet");
    Ok(info)
}

/// Forget the live session. A sync already running keeps its own
/// `Arc<SshDevice>` and finishes (or fails) on its own.
async fn drop_session(state: &AppState) {
    *state.device.lock().await = None;
    *state.device_info.write().await = None;
    *state.connected_host.write().await = None;
}


/// Save a device password into the OS keychain. Does not connect.
/// The `IpcSecret` wrapper length-caps the input and ensures the
/// plaintext isn't printable via Debug derives further up the
/// call chain.
#[tauri::command]
pub async fn save_device_password(password: IpcSecret) -> Result<(), String> {
    keychain::write_slot(KEYRING_DEVICE_USER, password.expose())
}

#[tauri::command]
pub async fn forget_device_password() -> Result<(), String> {
    keychain::forget_slot(KEYRING_DEVICE_USER)
}

/// Open an SSH session against the tablet.
///
/// `password` semantics:
/// - `None`: read the password from the OS keychain. If none stored,
///   returns an error so the renderer can show the password dialog.
/// - `Some(_)`: use the supplied password.
///
/// `remember` semantics:
/// - `Some(true)`: on a successful connect, persist `password` to the
///   keychain. Requires `password` to be `Some(_)`.
/// - Any other value: do **not** write the keychain.
///
/// The previous default was "always save on first successful
/// connect". The renderer is the choke point — if it's XSS'd, both
/// `save_device_password` and `connect_device` are reachable
/// programmatically. Requiring an explicit `remember: true` flag
/// means a hostile script that just wants to quietly probe
/// `connect_device` (e.g. to confirm a tablet is online) can no
/// longer overwrite the user's stored password as a side effect.
/// The dedicated `save_device_password` command remains the
/// canonical "store this" call.
#[tauri::command]
pub async fn connect_device(
    password: Option<IpcSecret>,
    remember: Option<bool>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<DeviceInfo, String> {
    let _connecting = state.connect_lock.lock().await;
    // Whatever the watcher currently sees (USB preferred); fall back
    // to USB so a Connect click before the first probe still works.
    let host = state
        .reachable_host
        .read()
        .await
        .clone()
        .unwrap_or_else(|| USB_HOST.to_string());
    // Resolve the password without persisting yet. Persisting before we
    // know the password is correct means a typo gets cached and the next
    // connect attempt silently uses the bad value.
    //
    // Audit fix M4: a parallel un-zeroized `Option<String>` shadow used
    // to defeat SecretString's zero-on-drop. The IPC layer now hands us
    // an `IpcSecret`, so the plaintext never lives in a plain String the
    // caller could Debug-print. We unwrap into SecretString immediately.
    let (secret, freshly_typed) = match password {
        Some(p) => (p.into_secret(), true),
        None => {
            let stored = keychain::read_slot(KEYRING_DEVICE_USER)
                .ok_or_else(|| "no password stored; pass one to connect_device".to_string())?;
            (SecretString::from(stored), false)
        }
    };

    let info = open_session(&app, &state, &host, secret.clone()).await?;
    // An explicit connect re-arms auto-connect after a Disconnect.
    state.auto_connect_suppressed.store(false, Ordering::Release);

    // Connection succeeded — persist only if the renderer explicitly
    // asked for it. If the OS keyring is unavailable (most often on
    // minimal Linux installs without `secret-service` /
    // `gnome-keyring` running), both `Entry::new` and `set_password`
    // can fail. We surface the failure as a `keyring:warning` event
    // so the UI can tell the user "we couldn't save your password";
    // silently logging makes the user wonder why their password
    // isn't being remembered.
    if freshly_typed && remember == Some(true) {
        use secrecy::ExposeSecret;
        if let Err(e) = keychain::write_slot(KEYRING_DEVICE_USER, secret.expose_secret()) {
            tracing::warn!("could not persist device password to keychain: {e}");
            let _ = app.emit(
                "keyring:warning",
                format!(
                    "Couldn't save the tablet password to the system keychain ({e}). \
                     You'll be asked again next time. On Linux this usually means \
                     `gnome-keyring` / `secret-service` isn't installed or running."
                ),
            );
        }
    }

    Ok(info)
}

/// Close the session and keep the watcher from reconnecting until the
/// tablet has gone away and come back (unplug, Wi-Fi drop).
#[tauri::command]
pub async fn disconnect_device(state: State<'_, AppState>) -> Result<(), String> {
    state.auto_connect_suppressed.store(true, Ordering::Release);
    drop_session(&state).await;
    Ok(())
}


/// Hard-delete every document in the tablet's Trash (those with
/// `deleted: true` in their `.metadata`). Returns the count of UUIDs removed.
///
/// After removing the files from the device, also cleans up any
/// corresponding entries in the local library so the "Tablet Trash" view
/// empties immediately without requiring a follow-up sync.
#[tauri::command]
pub async fn purge_device_trash(state: State<'_, AppState>) -> Result<usize, String> {
    let guard = state.device.lock().await;
    let dev = guard
        .as_ref()
        .ok_or_else(|| "not connected to a device".to_string())?;
    let purged = dev.purge_device_trash().await.map_err(err)?;
    let count = purged.len();
    drop(guard); // release device lock before taking library lock

    // Remove the purged UUIDs from the local library so the app's
    // "Tablet Trash" view reflects the change immediately. For each UUID:
    //   • archive_document: moves a live doc to archived_documents (no-op
    //     if the doc isn't in the live table or is already archived).
    //   • purge_archived_document: permanently removes it from archive.
    // Both errors are silently ignored — if the UUID was never in the
    // local library at all, there's nothing to clean up.
    if !purged.is_empty() {
        if let Ok(lib) = lib_arc(&state).await {
            for uuid in &purged {
                let _ = lib.archive_document(uuid, ArchiveReason::Device);
                let _ = lib.purge_archived_document(uuid);
            }
        }
    }
    Ok(count)
}

/// First host that answers on the SSH port: USB, then the configured
/// Wi-Fi address.
async fn probe(settings: &DeviceSettings) -> Option<String> {
    if is_reachable(USB_HOST, DEFAULT_PORT).await {
        return Some(USB_HOST.to_string());
    }
    if let Some(h) = &settings.wifi_host {
        if is_reachable(h, DEFAULT_PORT).await {
            return Some(h.clone());
        }
    }
    None
}

/// Connect with the keychain password if auto-connect is on, nothing
/// is connected, and the user hasn't disconnected since the tablet
/// appeared. A failure (wrong password, changed host key, …) is
/// reported once and suppresses retries until the tablet reappears.
async fn try_auto_connect(app: &AppHandle, host: &str) {
    let state = app.state::<AppState>();
    if !state.device_settings.read().await.auto_connect
        || state.auto_connect_suppressed.load(Ordering::Acquire)
        || state.device.lock().await.is_some()
    {
        return;
    }
    // A manual Connect in flight wins; we'll look again next tick.
    let Ok(_connecting) = state.connect_lock.try_lock() else {
        return;
    };
    if state.device.lock().await.is_some() {
        return;
    }
    let Some(stored) = keychain::read_slot(KEYRING_DEVICE_USER) else {
        return;
    };
    match open_session(app, &state, host, SecretString::from(stored)).await {
        Ok(_) => {
            // The renderer refetches `device_state` on this event.
            let _ = app.emit("device:reachable", true);
        }
        Err(e) => {
            tracing::warn!(host, "auto-connect failed: {e}");
            state.auto_connect_suppressed.store(true, Ordering::Release);
            let _ = app.emit("device:auto-connect-failed", e);
        }
    }
}

/// Background task started at app launch. Every 2s probes the USB
/// endpoint, then the configured Wi-Fi host, and emits
/// `device:reachable` events on changes. Drops a session whose host
/// stopped answering, and auto-connects when the tablet appears.
/// Cheap and platform-agnostic — no USB driver hooks needed.
///
/// The loop watches `AppState::shutdown_requested` and exits when the
/// app's `RunEvent::ExitRequested` handler sets it — without the flag,
/// the thread holds the `AppHandle` past Tauri's teardown and prevents
/// clean shutdown of the executor.
pub fn spawn_reachability_watcher(app: AppHandle) {
    // Run on a dedicated OS thread with its own tokio current-thread
    // runtime. Doing this from the Tauri `setup` callback fails because
    // neither tokio nor `tauri::async_runtime` has its reactor live yet
    // — they spin up later in Builder::run(). A standalone thread sidesteps
    // the ordering question entirely. The probes are tiny (a TCP connect
    // or two every 2s), so a private runtime is fine; SSH sessions are
    // opened on Tauri's runtime instead (see below).
    std::thread::Builder::new()
        .name("reenergyse-reachability".into())
        .spawn(move || {
            let rt = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(e) => {
                    tracing::error!("failed to start reachability watcher runtime: {e}");
                    return;
                }
            };
            rt.block_on(async move {
                let mut last: Option<Option<String>> = None;
                let mut misses = 0u32;
                // Snapshot the shutdown flag once; cloning the Arc
                // up front keeps the per-tick check off the AppHandle.
                let shutdown = {
                    let state = app.state::<AppState>();
                    state.shutdown_requested.clone()
                };
                loop {
                    if shutdown.load(Ordering::Acquire) {
                        break;
                    }
                    let state = app.state::<AppState>();
                    let settings = state.device_settings.read().await.clone();
                    let now = probe(&settings).await;
                    if last.as_ref() != Some(&now) {
                        *state.device_reachable.write().await = now.is_some();
                        *state.reachable_host.write().await = now.clone();
                        if now.is_none() {
                            // Tablet gone: the next appearance may
                            // auto-connect again.
                            state.auto_connect_suppressed.store(false, Ordering::Release);
                        }
                        let _ = app.emit("device:reachable", now.is_some());
                        last = Some(now.clone());
                    }

                    // Drop a session whose host stopped answering, so
                    // the pill doesn't claim "Connected" to an unplugged
                    // tablet and auto-connect can pick another route.
                    let connected = state.connected_host.read().await.clone();
                    if let Some(h) = connected {
                        let alive = now.as_deref() == Some(h.as_str())
                            || is_reachable(&h, DEFAULT_PORT).await;
                        misses = if alive { 0 } else { misses + 1 };
                        if misses >= MISSES_BEFORE_DROP {
                            tracing::info!(host = %h, "tablet unreachable; dropping session");
                            drop_session(&state).await;
                            misses = 0;
                            let _ = app.emit("device:reachable", now.is_some());
                        }
                    } else if let Some(h) = now.clone() {
                        // Open the session on Tauri's runtime so russh's
                        // background I/O task lives there, like a manual
                        // connect, rather than on this probe thread.
                        let app2 = app.clone();
                        let _ = tauri::async_runtime::spawn(async move {
                            try_auto_connect(&app2, &h).await;
                        })
                        .await;
                    }
                    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                }
            });
        })
        .expect("spawn reachability watcher thread");
}

#[cfg(test)]
mod tests {
    use super::{normalize_wifi_host, USB_HOST};

    #[test]
    fn wifi_host_empty_means_none() {
        assert_eq!(normalize_wifi_host(None).unwrap(), None);
        assert_eq!(normalize_wifi_host(Some("   ".into())).unwrap(), None);
    }

    #[test]
    fn wifi_host_is_trimmed() {
        assert_eq!(
            normalize_wifi_host(Some(" 192.168.1.40 ".into())).unwrap(),
            Some("192.168.1.40".into())
        );
        assert_eq!(
            normalize_wifi_host(Some("remarkable.local".into())).unwrap(),
            Some("remarkable.local".into())
        );
    }

    #[test]
    fn wifi_host_rejects_bad_input() {
        assert!(normalize_wifi_host(Some("192.168.1.40:22".into())).is_err());
        assert!(normalize_wifi_host(Some("a b".into())).is_err());
        assert!(normalize_wifi_host(Some("fe80::1".into())).is_err());
        assert!(normalize_wifi_host(Some(USB_HOST.into())).is_err());
    }
}
