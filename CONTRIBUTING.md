# Contributing to reEnergyse

Thanks for considering a contribution! This is a personal project, so
replies may be slow. If you know this area better than I do and
would like to take the project over, see "Taking over" in the
[README](README.md#taking-over).

reEnergyse is a small, privacy-focused
desktop app for managing a reMarkable tablet over USB, and it stays useful because
people like you file bugs, suggest features, and send patches.

This document covers the practicalities. The [Code of Conduct](CODE_OF_CONDUCT.md)
covers how we work together.

## Where to start

- **Found a bug?** Open a [bug report](https://github.com/maxinjapan/reEnergyse/issues/new).
  Logs from `Help → Open log directory` are gold — please attach them.
- **Have an idea?** Open a [feature request](https://github.com/maxinjapan/reEnergyse/issues/new).
  Describe the workflow you'd like, not just the feature.
- **Found a security issue?** Don't open a public issue. See
  [SECURITY.md](SECURITY.md) for private disclosure.
- **Want to pick up an issue?** Comment on the issue first so we don't
  duplicate effort.

## Two versions, mostly the same code

`macos/` and `windows/` are separate, self-contained projects that share
almost all of their code. The macOS version is developed first and changes
are copied to Windows afterwards. If you fix something in shared code,
please apply it to both, or say in the pull request that you haven't.

## Development setup

Prerequisites:

- **Rust** stable, ≥ 1.82 (`rustup install stable`)
- **Node.js** 20.19+ or 22.12+
- **npm** (ships with Node)
- **Tauri CLI** for bundle builds: `cargo install tauri-cli --version "^2.0.0"`

A tablet plugged in over USB is needed only for the device-dependent
smoke tests (and, of course, for actually using the app). Everything else
works against the fake device in `macos/crates/reenergyse-device/src/fake.rs`.

Clone, install UI deps, and you're ready:

```sh
git clone https://github.com/maxinjapan/reEnergyse
cd reEnergyse/macos      # or reEnergyse/windows
(cd ui && npm install)
```

## Everyday workflows

**Hot-reload dev loop** (Vite serves the UI; Rust rebuilds on change):

```sh
cargo tauri dev
```

**Build a macOS bundle** (`.dmg` + `.app` on Apple Silicon):

```sh
./build.sh           # bundle only
./build.sh --open    # ... and reveal in Finder
./build.sh --install # ... and copy to /Applications
./build.sh --dev     # quick: cargo run -p reenergyse-app --release
```

**Build the Windows installer** (see [docs/windows.md](docs/windows.md)):

```powershell
.\build.ps1          # NSIS installer
.\build.ps1 -Dev     # quick: build and run
```

**Run all checks locally** (there is no CI on this repository yet):

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --no-fail-fast
(cd ui && npx tsc --noEmit && npx eslint . && npm run build)
```

**Device-dependent smoke tests** (need a tablet plugged in):

```sh
# Tablet password: Settings → Help → Copyrights and licenses
MARGINALIA_RM_PASSWORD='...' \
    cargo test -p reenergyse-device --features ssh \
    --test ssh_smoke -- --ignored --nocapture

MARGINALIA_RM_PASSWORD='...' \
    cargo test -p reenergyse-sync \
    --test full_pull_smoke -- --ignored --nocapture
```

## Code style

- **Rust**: `cargo fmt` + `cargo clippy -- -D warnings`.
- **TypeScript / React**: `tsc --noEmit` + `eslint`.
- **Comments**: write *why*, not *what*. The code already says what it does.
- **Error handling**: `Result<T, E>` with `thiserror` in libraries; map to
  `String` at the Tauri IPC boundary. No `unwrap()` in non-test paths.
- **No emojis** in commit messages, code comments, or docs unless
  there's a concrete UI reason.

## Commit messages

We use [Conventional Commits](https://www.conventionalcommits.org/):

```
<type>(<scope>): <short summary>

<optional body — wrap at 72>
```

Types we use: `feat`, `fix`, `refactor`, `perf`, `test`, `docs`,
`build`, `ci`, `chore`, `style`. Scopes are usually a crate name or `ui`.

Examples from the history:

```
feat(render): grow the page to fit margin notes
fix(ui): unblock the three v1.0.0 UX dead-ends
build(deps): bump russh from 0.59 to 0.60
```

One logical change per commit is the goal; rebasing to clean up before
opening a PR is welcome.

## Pull requests

- **Small is good.** A 200-line PR gets reviewed; a 2000-line PR gets
  postponed. Split if you can.
- **Tests for behavioural changes.** New code path → new test. Bug fix
  → regression test that fails on `main` and passes with your change.
- **Update `CHANGELOG.md`** in the folder you changed. Add a line under the `[Unreleased]`
  section — `Added`, `Changed`, `Fixed`, `Security`, or `Removed`.
- **Run the checks above before opening a PR**, including the
  `no_egress` privacy test (part of `cargo test --workspace`).

## Licence

reEnergyse is dual-licensed under [MIT](LICENSE-MIT) **or**
[Apache-2.0](LICENSE-APACHE), at your option. By submitting a PR you
agree your contribution is licensed under the same terms, with no
additional restrictions. We don't ask you to sign a CLA.

## Help, questions, anything else

- General questions → open an issue.
- Private channel for sensitive things → see SECURITY.md.

Thank you. Patches that make this app more useful for everyone are
the entire point.
