# reEnergyse

[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#licence)

A privacy-respecting desktop app for managing documents on a reMarkable tablet, for macOS and Windows. No cloud, no telemetry; the app talks only to your tablet, over USB or (optionally) your own Wi-Fi.

The library lives in a single self-contained directory you control: every distinct file is stored once by content hash, every change to every document is captured as a new version, and any past version can be restored to the device or exported to disk.

![The reEnergyse library window, listing notebooks, PDFs and an EPUB](docs/screenshots/library-view.png)
<sub>The macOS version, shown with sample documents.</sub>

> [!IMPORTANT]
> **This is based on [reHydrate](https://github.com/dm807cam/rehydrate) by [@dm807cam](https://github.com/dm807cam), who deserves the credit for it.**
> The design, the architecture and most of the code are theirs. The original
> repository is no longer available, so that link may not work. This is an
> unofficial personal project under a different name, not endorsed by or
> affiliated with the original author. See [Credits](#credits).

> [!NOTE]
> **This is a personal project.** I changed the app to suit my own reMarkable
> Paper Pro, and I'm sharing it in case it helps someone else. It comes with no
> support and no guarantees. **If you know this area better than I do, you are
> very welcome to [take it over](#taking-over).**

## Two versions

| Folder | For | Version | State |
|---|---|---|---|
| [`macos/`](macos) | Apple Silicon Macs, macOS 11 or later | 1.1.2 | The main version, where most development happens |
| [`windows/`](windows) | 64-bit Windows 10 or 11 | 1.1.1 | **Behind the macOS version**, with much less testing |

Changes are made in the macOS version first and copied to Windows afterwards. The last copy was on 31 October 2026. If you have a Mac, use the macOS version.

## Before you use it

Sync writes to your tablet, and can delete documents from it. **Keep a separate backup of anything you care about**, and try it with unimportant documents first.

## Features

- Two-way sync over SSH, with live progress. The app can connect by itself when the tablet appears on USB or at a Wi-Fi address you set.
- Content-addressed storage, full version history and restore of any version.
- Archive with restore, and a view for emptying the tablet's Trash.
- Import of PDFs and EPUBs, plus images and Word documents, which are converted to PDF (Word needs a local LibreOffice).
- PDF export with your handwriting drawn onto the original pages: one document, a selection, a folder or everything. Repeat exports only write what changed.
- Folders, drag-and-drop, multi-select, sortable columns and search.
- Quick Look (Space), command palette (⌘K or Ctrl+K) and keyboard navigation.
- Several libraries, switchable from the toolbar.

## What is different from the original

The starting point was reHydrate 1.0.x. The main changes since then:

- **Renamed** from reHydrate to reEnergyse, with its own icon, so nobody confuses it with the original.
- **Annotated PDF export**, including notes in the margins, inserted note pages and the Paper Pro ink colours.
- **reMarkable Paper Pro fixes**, mostly documents that were skipped during sync ([details](docs/fix-rmpp-notfound.md)).
- **Bulk and incremental export**, image and Word import, tablet Trash, column sorting and more multi-select actions.
- **Automatic connection** over USB or Wi-Fi.
- **A Windows version** ([details](docs/windows.md)).
- **OCR and Ghost/WordPress publishing removed**, so SSH to the tablet is the only network path.
- Large source files split into smaller modules.

The full lists are in the [macOS changelog](macos/CHANGELOG.md) and the [Windows changelog](windows/CHANGELOG.md).

**Tablets:** reMarkable Paper Pro and reMarkable 2 on stock firmware. I use a Paper Pro; the original was developed on a reMarkable 2.

## Building and installing

There is a ready-made download for macOS. For Windows, you need to build the app yourself.

### macOS

**Download:** get the `.dmg` from the [Releases page](https://github.com/maxinjapan/reEnergyse/releases), open it and drag reEnergyse to Applications. It runs on Apple Silicon Macs (M1 or later) with macOS 11 or later.

The app is not signed with an Apple Developer ID, so macOS blocks the first launch. Try to open it once, then go to **System Settings → Privacy & Security**, scroll down and choose **Open Anyway**.

**Build it yourself:** you need Rust 1.82 or later, Node.js 20.19+ or 22.12+, npm and the Tauri CLI. The build script does not support Intel Macs.

```sh
git clone https://github.com/maxinjapan/reEnergyse
cd reEnergyse/macos
cargo install tauri-cli --version "^2.0.0"
./build.sh             # build the .app and .dmg
./build.sh --install   # ... and copy the app to /Applications
./build.sh --dev       # or build and run directly
```

The bundle ends up in `macos/target/aarch64-apple-darwin/release/bundle/`. If macOS blocks the first launch, allow it as described above.

macOS also asks for **Local Network** access when the tablet first connects. Allow it, or the app cannot reach the tablet. [PACKAGING.md](macos/PACKAGING.md) covers signing.

### Windows

You need the Microsoft C++ Build Tools, Rust 1.82 or later, Node.js 22.12 or later and the Tauri CLI. [docs/windows.md](docs/windows.md) explains how to install each one.

```powershell
git clone https://github.com/maxinjapan/reEnergyse
cd reEnergyse\windows
cargo install tauri-cli --version "^2.0.0" --locked
.\build.ps1          # build the installer
.\build.ps1 -Dev     # or build and run directly
```

The installer ends up in `windows\target\x86_64-pc-windows-msvc\release\bundle\nsis\`. It is unsigned, so SmartScreen will warn you the first time: choose **More info → Run anyway**.

### Connecting the tablet

Plug the tablet in over USB and press **Connect**. The password is on the tablet under **Settings → Help → Copyrights and licenses**. For Wi-Fi, enable SSH over Wi-Fi on the tablet, then enter its address in the app's connection status menu.

## Known issues

- Exported and rendered pages can look low-resolution when zoomed in, especially imported images and Word documents.
- Annotations on EPUBs are not included in exports.
- There is no auto-update and no CI on this repository.
- Windows: some labels still use Mac terms, such as "⌘" and "Reveal in Finder".
- Windows: `build.ps1 -DebugProfile` is accepted but currently has no effect.

## Project layout

```
macos/       the macOS app, a complete project of its own
windows/     the Windows app, likewise
docs/        architecture and technical notes for both
```

Inside each app folder:

```
crates/
  rm-parser/          reMarkable .rm file parser
  reenergyse-core/    blob store, manifests, version log
  reenergyse-device/  tablet connection: trait, fake and SSH
  reenergyse-sync/    sync engine
  reenergyse-render/  handwriting to PDF, annotated PDFs
  reenergyse-app/     Tauri application
ui/                   React and TypeScript interface
```

[docs/architecture.md](docs/architecture.md) is the best place to start, and [CONTRIBUTING.md](CONTRIBUTING.md) lists the development commands. [SECURITY.md](SECURITY.md) covers the threat model.

## Taking over

This is a personal project, so updates may be slow or stop altogether. If you know Rust, Tauri or the reMarkable better than I do, I would be happy for you to take it further:

- **Fork it** and develop it in your own direction. You don't need to ask.
- **Take over the project.** [Open an issue](https://github.com/maxinjapan/reEnergyse/issues) and we can sort out the handover.
- **Send a pull request** if you only want to fix something.

If you are the original author and would like something changed here, please open an issue too.

## Credits

- **[@dm807cam](https://github.com/dm807cam) (Dennis Mayk)** created the original [reHydrate](https://github.com/dm807cam/rehydrate). This project would not exist without that work.
- **[Lyr](https://github.com/Lyr-7D1h/remarkable-lines)** wrote `remarkable_lines` (MIT), which `crates/rm-parser` is a modified copy of.
- **[rmscene](https://github.com/ricklupton/rmscene)** and the other projects listed in the [parser's README](macos/crates/rm-parser/README.md) worked out the reMarkable file format.

This repository is not a GitHub fork and does not contain the original commit history, because the original repository is no longer available. The code is nevertheless derived from it, and was modified as described above.

I made my changes with a lot of help from Claude, an AI coding assistant. I decided what to build and what to publish, so any mistakes are mine, not the tool's.

## Licence

The original reHydrate was released under either the [MIT licence](LICENSE-MIT) or the [Apache License 2.0](LICENSE-APACHE), at your option. This version keeps the same terms and the original copyright notice. Contributions are accepted under the same dual licence.

reMarkable is a trademark of reMarkable AS. This project is not affiliated with or endorsed by reMarkable AS.
