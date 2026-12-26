# Security & threat model

reEnergyse is a desktop app that mirrors a reMarkable tablet over USB-ethernet
(or, if configured, Wi-Fi) into a local, content-addressed library on the user's machine. This document
records the threat model the v1.0 codebase was built against and the
mitigations in place — so contributors and security-minded users can audit
the trade-offs without reading every commit message.

## Trust boundaries

| Boundary | Who's trusted | Who's not |
| --- | --- | --- |
| Local machine | The OS, the user account running reEnergyse | Other local users; processes running as another UID |
| Device over USB-ethernet | The tablet physically plugged in by the user | Arbitrary servers reachable at `10.11.99.1` |
| Tablet's xochitl filesystem | The reMarkable firmware as shipped | Files placed in the tree by other apps or by an attacker with prior device access |
| Local library on disk | The user account's home directory | Anyone with read access to that directory |
| Imported PDFs / EPUBs | Files the user dropped onto the window or picked via the file dialog | The renderers that parse them (printpdf, image, lopdf) — treated as untrusted parsers |

## Network surface

reEnergyse has **one** network path: **SSH/SFTP to the tablet** via
`russh` + `russh-sftp`.

- The default endpoint is `10.11.99.1:22`, the tablet's USB-ethernet
  address. A Wi-Fi address can be added in the status-pill popover; it is
  empty by default.
- While running, the app probes those addresses to see whether the tablet
  is reachable.
- With **Connect automatically** on (the default) and a saved password,
  it logs in as soon as the tablet appears. Otherwise it connects only
  when you press **Connect**. Documents are only transferred on **Sync**.

Earlier builds also offered opt-in HTTP egress (Ollama OCR and
Ghost / WordPress publishing). Those features have been removed.
`tests-integration/tests/no_egress.rs` asserts that every non-Tauri
crate in the workspace is free of HTTP clients and that `ureq` is
absent from `Cargo.lock` altogether — that failing test is the wall against
accidental egress.

The Tauri webview's CSP keeps `connect-src` to `'self'` and Tauri's
own IPC bridge. The renderer never loads remote URLs — images come
from local blobs (`data:`/`blob:` URLs) only.

## SSH host-key verification

**v1.0 uses persistent TOFU (Trust On First Use).** The first
successful connection to `10.11.99.1:22` records the tablet's host
key fingerprint in a per-app `known_hosts.json` (mode `0o600`).
Every subsequent connect compares the live key against the stored
fingerprint:

- Match → connection proceeds normally.
- Mismatch → reEnergyse refuses to connect and surfaces a
  `HostKeyChanged` error naming the expected and observed
  fingerprints. The user has to manually delete the stored entry
  (or factory-reset the tablet so its key actually changed) before
  another connect attempt can succeed.

The fingerprint is committed *after* successful authentication, so
an attacker who can intercept the very first connect (before any
key has been recorded) can still pin themselves as the trusted
host — that's the classic TOFU compromise window. The threat model
assumes the first connect happens over a trusted USB cable to a
tablet the user physically owns; anyone running reEnergyse against
an SSH endpoint they did NOT just unbox should verify the recorded
fingerprint out-of-band before relying on the persistence guarantee.

A future release may add explicit fingerprint pinning at config
time so users can avoid the TOFU window entirely.

## Credentials

- The SSH password the tablet shows under *Settings → Help → Copyrights and
  licenses → "GPLv3 Compliance"* is stored in the OS keyring via the
  `keyring` crate: the system Keychain on macOS and Credential Manager
  on Windows. Source builds on other platforms fall back to keyring's in-memory mock store unless the workspace is
  rebuilt with the corresponding backend feature (`linux-native` /
  `sync-secret-service` for Linux);
  those configurations are untested.
- The password is held in memory as `secrecy::SecretString`, which
  zero-fills on drop. The only places it's materialised as a `String`
  are the keyring write (`set_password`) and the russh `authenticate_password`
  call; both are scoped to the connect path.
- If `keyring::Entry::new` or `set_password` returns an error (e.g.
  Keychain access denied), the app surfaces a `keyring:warning` toast
  — the password is **not** silently written to plaintext.
- `forget_device_password` deletes the keyring entry.

## Untrusted device data

The tablet is treated as **untrusted** even though most users own theirs:
firmware bugs, third-party hacks (e.g. KOReader), and prior device
compromise are realistic. Every device-sourced byte is filtered:

- **File sizes** are capped at 512 MiB per file (`MAX_REMOTE_FILE_BYTES`).
  A malicious tablet can't OOM the client by serving an enormous file.
- **Recursion** during `fetch_subtree` is bounded at 16 levels and
  symlinks are skipped, so a directory loop on the device can't trap us.
- **Manifest paths** are validated against `Manifest::validate_paths`:
  no `..`, no absolute / `~` / `\\` / `:`, no control characters, no
  trailing dots / spaces, no Windows reserved names (`CON`, `PRN`, …).
  This applies to every path before the library reconstructs the document
  on disk or opens a cache file.
- **Export filenames** are sanitised with the same Windows-safe rules
  (`sanitize()` in `commands.rs`).
- **PDF / EPUB body extensions** are allow-listed to `{pdf, epub}` so a
  manifest can't trick `open_document` into materialising an executable
  type for the OS opener.
- **Magic-byte sniff** on imported PDFs / EPUBs (`%PDF-` / `PK\x03\x04`)
  guards against a renamed file confusing the library.

## Renderer trust boundary

reEnergyse ships the Tauri webview as a **trusted renderer** — the
frontend is allowed to call any registered Tauri command. This means a
compromised renderer (XSS in third-party deps, etc.) can read the entire
library through the existing commands. v1.0 mitigations:

- **`devtools` is disabled by default and absent from release builds.**
  The feature flag is opt-in (`default = []` on `reenergyse-app`).
  Contributors enable it explicitly with `--features devtools` (or
  via `./build.sh --dev` or `.\build.ps1 -Dev`, which adds the flag for you). The bundle
  build script builds with `--no-default-features` as belt-and-suspenders
  so end users can never open the inspector and arbitrary-JS-evaluate.
- **CSP** locks `script-src` to `'self'` — no inline scripts, no remote
  scripts. `style-src 'unsafe-inline'` remains as a v1.0 carve-out for
  React inline styles; it'll be tightened in a follow-up.
- **No HTTP clients in the renderer**, so a compromised renderer can't
  exfiltrate to a remote endpoint without help from the Rust side.
- **`tauri-plugin-opener`** is the only OS-handler bridge. It's invoked
  only with paths inside reEnergyse's cache directory and only for
  `{pdf, epub}` extensions.

## Imported files

- `import_file` (picker) and `import_dropped_file` (drag-drop) both apply
  the magic-byte sniff and a 512 MiB cap before staging bytes to a
  `tempfile::NamedTempFile` (auto-deletes on panic / error).
- The parsers (`printpdf`, `image`, `lopdf`) are treated as **untrusted
  code paths** — they parse arbitrary bytes the user supplied. Past
  versions of `image` have had CVEs in their JPEG / PNG decoders.
  reEnergyse keeps these crates on pinned versions and updates them in
  release notes when CVEs land.

## Logs

The tracing log writes to a daily-rotated file under the platform's data
directory. The log retention is capped at 30 files (`LOG_RETENTION_FILES`)
and `read_tail` streams newest-first instead of loading every file into
memory.

Logged content is **trace-level for routine operations and warn / error
for failures**. We make a best effort to avoid logging:

- The SSH password (never logged; `SecretString::expose_secret` is only
  ever passed to `set_password` / `authenticate_password`).
- Full document contents.

We **do** log document UUIDs and visible names, file paths inside the
library, and the tablet's exec-output strings. Treat log files as
sensitive data on multi-user systems.

## What's deliberately out of scope for v1.0

- **Auto-update**: there is none. Users get new versions only by
  downloading them. We didn't want to ship an updater without a
  code-signing infrastructure to back it.
- **Sandboxing of imported PDFs**: a malicious PDF that exploits a
  decoder bug would run with the app's privileges. v1.0 relies on
  upstream decoders being CVE-clean.
- **Explicit SSH host-key pinning at config time**: today's flow is
  persistent TOFU (see above), which still has a first-connect
  window. A pinned-fingerprint config option would close it.
- **Telemetry**: there is none, by design.

## Reporting

Found a security issue? Please report it privately through GitHub's
[Report a Vulnerability](https://github.com/maxinjapan/reEnergyse/security/advisories/new)
flow on this repository. This is a personal project, so please allow for a slow reply. Please don't open a public issue for security-sensitive
matters.

If you can't use the GitHub flow, open a minimally-detailed public
issue saying you have a security report to share and asking for a
private channel; a maintainer will follow up.

### Supported versions

Only the current `main` branch is supported, on a best-effort basis.
