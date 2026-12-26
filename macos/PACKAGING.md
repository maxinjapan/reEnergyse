# Packaging reEnergyse for distribution

`cargo run -p reenergyse-app --release` runs the app from source. For
distributable installers the project uses Tauri's bundler, run locally
through `./build.sh`.

The macOS `.dmg` on the GitHub Releases page is built locally with this
script and uploaded by hand; there is no release or CI workflow. The original project's GitHub Actions files are not included.
The build script targets Apple Silicon macOS only.

## Prerequisites for local builds

```sh
cargo install tauri-cli --version "^2.0.0"
```

`./build.sh` is the one-liner. By default it produces
`reEnergyse_<version>_aarch64.dmg` plus the unwrapped `.app` under `target/aarch64-apple-darwin/release/bundle/`. It also prints
the SHA256 of the `.dmg`.

```sh
./build.sh             # produce the .dmg + .app
./build.sh --open      # ... and reveal the bundle in Finder
./build.sh --install   # ... and copy the .app to /Applications
./build.sh --skip-ui   # reuse ui/dist (faster repeat builds)
./build.sh --dev       # cargo run -p reenergyse-app --release (no bundle)
./build.sh --dev --debug
```

The bundle mode requires an Apple Silicon host; the script refuses
to run on x86_64 because it only targets ARM.

If you'd rather drive `cargo tauri build` yourself, the equivalent
manual invocation is:

```sh
(cd ui && npm ci && npm run build)
cargo tauri build \
  --target aarch64-apple-darwin \
  --bundles app,dmg \
  -- --no-default-features
```

`cargo tauri dev` runs the hot-reload workflow with Vite serving
the UI directly (no static bundle needed). Use it for iteration
where you don't need a `.dmg`.

Why no `beforeBuildCommand` in `tauri.conf.json`? In a Cargo
workspace with `projectPath: crates/reenergyse-app`, `tauri-action`'s
cwd handling silently desyncs relative paths in the build hook —
`../../ui` resolves one directory too high on CI runners and `tauri
build` then fails on every platform with `ENOENT package.json`.
Pre-building the UI explicitly (in `build.sh` or by hand) is more robust.

## `--no-default-features` is mandatory

The `devtools` feature on `reenergyse-app` is opt-in (`default = []`).
Contributors who want the webview inspector enable it with
`--features devtools` (`./build.sh --dev` does this automatically).
`build.sh` builds with `--no-default-features` as
belt-and-suspenders: even if a future change to the crate added a
default feature, the flag prevents the inspector from slipping into
a shipped binary — the renderer can call any registered Tauri command,
so an open DevTools is a security boundary skip. The manual snippet
above includes it too.

## What's left

### Icons

Done — the icon set is generated from `assets/logo.svg` via
`tauri icon`. Sizes up to 32 px use `assets/logo-small.svg`, a simpler
drawing with a larger bolt, so they stay readable:

- `icons/32x32.png`, `128x128.png`, `128x128@2x.png` (generic)
- `icons/icon.icns` (macOS)
- `icons/icon.ico` (kept for future Windows builds)

Regenerate with `npx @tauri-apps/cli icon ../../assets/logo.svg` from
`crates/reenergyse-app/`. That command uses one drawing for every size,
so the small sizes inside `32x32.png`, `icon.icns` and `icon.ico` then
need replacing with ones made from `logo-small.svg`. `bundle.active` is `true` in
`crates/reenergyse-app/tauri.conf.json`.

### macOS signing + notarization

`tauri.conf.json` ships with `signingIdentity: "-"` — the magic
value that tells Tauri (and the underlying `codesign`) to **ad-hoc
sign** the whole bundle. Required even without a Developer ID,
because:

- On Apple Silicon, the linker stamps an ad-hoc signature on the
  Mach-O executable that claims the bundle has sealed resources.
- Without a follow-up `codesign --force --deep --sign -` on the
  bundle, those resources aren't actually sealed (`codesign -dv`
  reports `Sealed Resources=none`).
- The kernel rejects the signature mismatch at load time, and
  macOS shows the misleading **"App is damaged and can't be
  opened"** error — even with right-click → Open, even with
  `xattr -d com.apple.quarantine`. The bundle is unlaunchable.

`signingIdentity: "-"` produces a properly self-consistent ad-hoc
bundle that passes the kernel check. Gatekeeper still warns on
first launch (right-click → Open clears it) because there's no
Developer ID, but the app actually launches.

For a real Developer ID build, replace with:

- `signingIdentity`: the common name of your Developer ID
  Application certificate, e.g. `"Developer ID Application: Your
  Name (TEAMID)"`.
- `providerShortName`: your App Store Connect provider short name
  (only needed if your Apple ID is on multiple teams).
- `entitlements`: path to a `.plist` if you need the hardened
  runtime with specific exceptions. The app does not currently
  need any.

Notarization requires environment variables at `tauri build` time:

```sh
export APPLE_ID='you@example.com'
export APPLE_PASSWORD='app-specific-password'
export APPLE_TEAM_ID='ABCDE12345'
cargo tauri build -- --no-default-features
```

The app makes no outbound network calls beyond the tablet (`10.11.99.1`
over USB, or the Wi-Fi address you configure) — see `SECURITY.md`. The default sandbox profile is
fine.

### Verifying a build is clean

After `cargo tauri build`, the bundle lands in
`target/aarch64-apple-darwin/release/bundle/dmg/`. Smoke checks
before shipping:

1. Install the bundle on a clean Mac (or a fresh user account).
2. Launch with the device unplugged. Welcome screen renders, status
   pill shows "No tablet". App is fully usable for browsing an existing
   library in read-only mode.
3. Plug the device in. Pill turns green. Connect → password dialog →
   sync. Library list populates.
4. Disconnect cable mid-sync. App reports the partial sync, library
   stays internally consistent (`Verify` reports zero issues).
5. Run the privacy-invariant test (`cargo test --test no_egress`) to
   confirm the bundle attempts no external network destinations
   besides the tablet.

### Auto-update

Not configured. The design says auto-update should be opt-in. When you
add it, do not enable check-on-launch by default — keep the
no-telemetry-out-of-the-box invariant.
