# Windows port — what changed and how to build

The code in [`windows/`](../windows) is a straight port of the macOS
version in [`macos/`](../macos) to Windows x86_64. The Rust business logic is unchanged; only the build
plumbing and the platform configuration were adapted.

---

## Build prerequisites

Install these on the Windows machine before attempting a build. Versions
are the minimum tested; newer patch releases are fine.

### 1 — Microsoft C++ Build Tools

Rust's `x86_64-pc-windows-msvc` target links against the MSVC toolchain,
so you need the Visual Studio Build Tools even if you never open Visual Studio.

**Option A (recommended for headless build machines)**
Download **Build Tools for Visual Studio 2022** from
https://visualstudio.microsoft.com/downloads/ → "Tools for Visual Studio".

During installation, select the **"Desktop development with C++"** workload.
That pulls in:

| Component | Minimum version |
|-----------|-----------------|
| MSVC v143 (x64 toolchain) | 14.40 |
| Windows 11 SDK | 10.0.22621 |
| CMake tools for Windows | 3.28 |

**Option B** — a full Visual Studio 2022 install (Community or higher) with
the same "Desktop development with C++" workload works identically.

> If you already have an older MSVC install, run the Visual Studio Installer
> and verify that the SDK and toolchain versions above are present.

### 2 — Rust (via rustup)

Install `rustup` from https://rustup.rs/. During setup, choose the default
host triple `x86_64-pc-windows-msvc`.

After installation:

```powershell
rustup update stable
rustup target add x86_64-pc-windows-msvc
```

| Component | Minimum |
|-----------|---------|
| rustup | 1.27 |
| Rust stable toolchain | 1.82 (pinned in `rust-toolchain.toml`) |
| Target: `x86_64-pc-windows-msvc` | — |

The `rust-toolchain.toml` in `windows/` pins the channel to `stable` and
automatically installs `rustfmt` and `clippy` on first use.

### 3 — Node.js 22 LTS

Vite 8 requires Node ≥ 20.19 or ≥ 22.12. Install Node 22 LTS from
https://nodejs.org/.

| Component | Minimum |
|-----------|---------|
| Node.js | 22.12 (LTS) |
| npm | 10.x (ships with Node 22) |

### 4 — Tauri CLI

```powershell
cargo install tauri-cli --version "^2.0.0" --locked
```

Verify with `cargo tauri --version`. The build script (`build.ps1`) checks
for `cargo-tauri` and fails early if it is missing.

| Component | Version |
|-----------|---------|
| cargo-tauri | 2.x (^2.0.0) |

### 5 — WebView2 Runtime

Tauri's webview backend on Windows is **Microsoft Edge WebView2**.

- **Windows 11** — WebView2 is pre-installed (version 109+). No action needed.
- **Windows 10** — The NSIS installer produced by this repo is configured with
  `webviewInstallMode: downloadBootstrapper`, which downloads and silently
  installs WebView2 at app-install time if it is not already present.
  For development builds (no installer), install the WebView2 Runtime manually:
  https://developer.microsoft.com/en-us/microsoft-edge/webview2/

### 6 — Git for Windows

https://git-scm.com/download/win

Only needed to clone the repository.

| Component | Minimum |
|-----------|---------|
| Git for Windows | 2.44 |

### 7 — Optional: supply-chain audit tools

Not needed for a plain build.

```powershell
cargo install --locked cargo-audit
cargo install --locked cargo-deny
```

---

## Building locally

Run these from the `windows` folder.

### Full release installer

```powershell
.\build.ps1
```

Produces `target\x86_64-pc-windows-msvc\release\bundle\nsis\reEnergyse_<ver>_x64-setup.exe`.

### Fast dev iteration (no installer)

```powershell
.\build.ps1 -Dev          # builds and launches with DevTools enabled
.\build.ps1 -Dev -NoRun   # builds without launching
```

### Skip the UI rebuild when only Rust changed

```powershell
.\build.ps1 -SkipUi
```

Run `.\build.ps1 -Help` for the full flag reference.

---

## What was changed from the macOS source

Everything under this heading is a difference from the macOS version.
No Rust business logic was modified.

### `Cargo.toml` — keyring backend

```toml
# Before
keyring = { version = "3", features = ["apple-native"] }

# After
keyring = { version = "3", features = ["windows-native"] }
```

`keyring` is a cross-platform crate that routes to the OS credential store.
`apple-native` uses the macOS Keychain; `windows-native` uses the Windows
Credential Manager (DPAPI-backed). The rest of the keyring surface
(`keychain.rs` — `read_slot`, `write_slot`, `forget_slot`) is unchanged.

### `crates/reenergyse-app/tauri.conf.json` — bundle targets

```jsonc
// Before
"targets": ["app", "dmg"],
"macOS": { "minimumSystemVersion": "11.0", ... }

// After
"targets": ["nsis"],
"windows": { "webviewInstallMode": { "type": "downloadBootstrapper" } }
```

- `nsis` is Tauri's NSIS-based Windows installer; it produces a standard
  `*-setup.exe` that writes to `Program Files` and registers an uninstaller.
- `webviewInstallMode: downloadBootstrapper` instructs the installer to
  download and install the WebView2 runtime silently on machines that do not
  have it (mainly older Windows 10 installs).
- The `macOS` section was removed; it is macOS-bundle-only and Tauri ignores
  it on Windows, but removing it keeps the config clean.

### `rust-toolchain.toml` — pinned target

```toml
# Added
targets = ["x86_64-pc-windows-msvc"]
```

Ensures `rustup` installs the correct target automatically on first build.
Without this, a plain `cargo build` on a fresh toolchain install would fall back to whatever default target rustup chose.

### `build.ps1` — PowerShell build script (new)

Windows equivalent of `macos/build.sh`. Supports the same workflow modes
(`-Dev`, `-SkipUi`, `-NoRun`) and performs the same pre-build
checks (tauri-cli present, target installed, UI built). The release-mode
path runs `cargo tauri build --target x86_64-pc-windows-msvc --bundles nsis
-- --no-default-features` and hard-asserts that a non-empty `.exe` was
produced before printing the SHA256.

### `.gitignore` — Windows build artefacts

```
*.exe
*.pdb
*.msi
```

Added so the NSIS output and debug symbols are not accidentally staged.

### `deny.toml` — updated rationale strings

The gtk-rs ignore entries (unmaintained GTK3 bindings pulled by Tauri's
Linux build glue) carry the note *"we ship Windows only"* instead of
*"we ship macOS only"*. The ignores themselves are unchanged; the GTK3
crates do not appear in a Windows Tauri build's dependency graph, so the
entries are effectively inert but harmless to leave in.

---

## What did NOT need to change

The following were verified cross-platform and required no modification:

- **All Rust crates** (`rm-parser`, `reenergyse-core`, `reenergyse-device`,
  `reenergyse-render`, `reenergyse-sync`).
- **File-permission code** — already gated with `#[cfg(unix)]` /
  `#[cfg(not(unix))]` in `config.rs` and `known_hosts.rs`.
- **SSH/SFTP** — `russh` and `russh-sftp` are pure Rust and cross-platform.
- **SQLite** — `rusqlite` with the `bundled` feature compiles SQLite from
  source; no system library dependency.
- **PDF render** — `lopdf`, `printpdf`, `image` are pure Rust.
- **File locking** — `fs4` is cross-platform.
- **Path resolution** — `directories::ProjectDirs` produces the correct
  Windows path (`%APPDATA%\reEnergyse\`) automatically.
- **UI (React/TypeScript)** — the entire `ui/` tree is platform-agnostic.
- **Tauri plugin-drag** — `tauri-plugin-drag` supports Windows natively;
  no changes to the drag-out workflow.
- **`Info.plist`** — left in place; Tauri only reads it for macOS bundles.
