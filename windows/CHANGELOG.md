# Changelog

All notable changes to reEnergyse are recorded here. The format is loosely
based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and
the project follows [Semantic Versioning](https://semver.org/) once it
hits `1.0.0`. Pre-1.0 releases may break compatibility freely; the
library on-disk format is forward-stable from `0.9.0`.

> Entries up to and including **1.0.1** describe the original
> [reHydrate](https://github.com/dm807cam/rehydrate) by
> [@dm807cam](https://github.com/dm807cam). Later entries are changes made
> in this project. Issue and PR numbers such as `#60` refer to the original
> repository, which is no longer available.

## [Unreleased]

Catch-up with the macOS fork (reHydrate 1.1.1 → 1.1.2 and its
unreleased work). The Windows port previously carried only the 1.1.1
bug-fix batch; it now shares the macOS code base apart from the
Windows build and packaging settings.

### Added

- **Features from macOS 1.1.1 that the Windows port lacked:**
  server-side "Export PDFs to…" folder picker
  (`pick_export_directory`), image drag-import (PNG / JPEG / GIF /
  BMP / TIFF / WEBP → single-page PDF), Word-document drag-import
  (`.docx` / `.doc` / `.odt` / `.rtf` via a local LibreOffice, looked
  up under `Program Files` or on `PATH`), the Tablet Trash view with
  its "Empty Tablet Trash…" button, archive multi-select, the sticky
  selection bar and refresh buttons. The `commands.rs` monolith is
  now split into `commands/` like on macOS.
- **Automatic connection to the tablet over USB or Wi-Fi.** The app
  watches for the tablet at `10.11.99.1` (USB) and, if set, a Wi-Fi
  address, and connects on its own when the password is saved in
  Credential Manager. Wi-Fi address and the "Connect automatically"
  toggle live in the status-pill popover. Wi-Fi needs SSH over Wi-Fi
  enabled on the tablet.

### Fixed

- **Files dropped onto a folder landed in the root.** Drops,
  Import… and Ctrl+I now import into the folder being viewed.

### Removed

- **Ollama OCR and Ghost/WordPress publishing.** "Convert to text…",
  the Transcript drawer, the OCR progress chip, auto-OCR at startup and
  the Settings modal (whose only tabs were Ollama and Publishing) are
  gone, along with the `reenergyse-ocr`, `reenergyse-publish` and
  `reenergyse-http` crates. reEnergyse now makes no HTTP requests; SSH to
  the tablet is its only network path. Libraries that already hold
  transcripts still open, export, push and GC as before (transcripts
  stay in the version history but are no longer shown). Saved
  Ghost/WordPress credentials are not deleted automatically; remove the
  `reEnergyse` entries `ghost-admin-credentials` and
  `wordpress-application-password` in Windows Credential Manager if
  you had any.

### Fixed

- **Annotated-PDF export rendering.** Pen and highlighter strokes are now
  composited onto the source PDF with a single uniform device→point scale
  (no more ~2.4× vertical squash) and the page grows to fit notes drawn in
  the margins instead of clipping them. reMarkable Paper Pro palette
  colours (e.g. the second green, code 10) render in colour instead of
  black. reMarkable Paper Pro `.content` (formatVersion 2) page lists are
  parsed, so annotated PDFs no longer export without their ink.
- **Inserted note pages.** Notebook pages added *between* PDF pages
  (reMarkable `redir == null`) are now spliced in as their own pages
  instead of being stamped on top of the adjacent PDF page.
- **Drag-out export now includes annotations.** Dragging a PDF out used to
  copy the source verbatim; it now composites the `.rm` annotation layers
  like the bulk export does.
- **Legacy (RM2 / formatVersion-1) annotation scaling.** The new uniform
  device-pixel scale is correct for Paper Pro documents but wrong for older
  documents, whose ink is stored in bestFit *screen* coordinates
  (1404×1872) — it scaled them ~2× too large and threw corner marks off the
  page. The overlay now picks the coordinate system per document, restoring
  correct placement for legacy files while keeping the Paper Pro behaviour.

### Added

- **"Re-export everything (overwrite existing)" export option.** A new
  checkbox in the export dialog (default off) forces a full re-export,
  overwriting files the incremental check would otherwise skip.
- **Renderer-aware incremental export.** The `.reenergyse-export.json` state
  now records the renderer output version; a renderer change re-exports the
  affected files automatically, so rendering fixes reach already-exported
  PDFs without a manual force.

## [1.1.1] — 2026-05-21

Bug-fix and refactor release. No on-disk format changes; libraries
created by 1.0.x are fully compatible. The Windows bundle is still
the same shape (unsigned MSIX/exe via `build.ps1`; first launch
goes through SmartScreen "More info → Run anyway").

### Fixed

- **Sync (rMPP)**: replaced the substring-only "No such file"
  classifier with a typed `russh_sftp::protocol::StatusCode::NoSuchFile`
  match plus a case-insensitive substring fallback. The substring
  path matched `"NoSuchFile"` (the russh-sftp Debug spelling) but
  missed `"No such file"` (the RMPP Display string), so a benign
  "directory does not exist" was being demoted to
  `DeviceError::Other` and skipping the whole document on every
  sync. Five new unit tests pin the contract.
- **Sync (rMPP)**: the optional `xochitl/<uuid>.thumbnails` probe
  used to swallow *every* error — a transient SFTP failure
  silently dropped the thumbnails subtree and the document was
  still recorded as a successful sync. It now routes through the
  same classifier as the sibling `<uuid>/` probe: `NotFound` is
  benign, anything else propagates.
- **Purged documents re-appearing on the next pull.** If the
  user purged a document while the tablet was unreachable, the
  immediate SFTP delete failed and the local `sync_state` row was
  wiped; the next pull saw the doc still on the device,
  classified it `New`, and re-downloaded it. A new
  `device_deletion_queue` SQLite table (migration `0008`)
  persists purge intent across sessions and the pull engine
  consumes it before classifying each device entry.
- **Dropped files always importing to root** regardless of which
  folder row was the drop target. `Library::import_file` now
  takes `parent_id: Option<&str>`, the `import_dropped_file` IPC
  plumbs it through, and `FolderRow.onDrop` intercepts OS file
  drops (via `e.dataTransfer.files`) before the event can bubble
  to the root handler. Files dropped on a folder row now land in
  that folder.
- **Sync button disabled when only folder operations were
  pending.** `PushPlan` gained `pending_folders: usize`,
  populated from `Library::list_pending_folder_pushes`, and the
  UI gates the Start button on
  `totalActive > 0 || pending_folders > 0`.
- **Empty Tablet Trash didn't refresh the UI** — the IPC handler
  succeeded but the renderer never called `refreshLibrary()`, so
  the Tablet Trash view kept showing the rows that had just been
  hard-deleted.
- **Subfolder expand state lost on app restart.** The sidebar
  folder tree now persists the open-folder set in `localStorage`
  under `rh.expanded`. Read and write paths are `try/catch`
  wrapped so a corrupted value or sandboxed WebView origin
  degrades to "start collapsed".
- **Folder expand indicator visually indistinguishable.**
  Replaced the `▸` / `•` glyphs with a 10×10 SVG chevron that
  rotates 90° when open (150 ms ease transition). Leaf folders
  render no indicator at all.
- **Log filename extension.** The rolling appender now produces
  `reenergyse.YYYY-MM-DD.log` (`.log` last) instead of
  `reenergyse.log.YYYY-MM-DD`, which the OS treated as having
  extension `.YYYY-MM-DD` and refused to open as text.
- **`RUST_LOG=reenergyse=debug` was a no-op** because no crate
  is named `reenergyse` — they're all `reenergyse_app`,
  `reenergyse_sync`, etc. The default filter now enumerates
  every crate explicitly so debug events actually reach the log
  file.
- **Sync activity in the log.** Both pull and push phases emit
  `tracing::info!` events on start, per-document, and completion.
  The log was previously silent during sync.
- **Text selection on multi-select toolbar.** `user-select: none`
  on `.selection-bar` so shift-clicking its buttons no longer
  drags a selection across the surrounding document list.

### Changed (internal)

Three of the largest source files were split into per-concern
modules. Public APIs, Tauri command names, and on-disk artefacts
are unchanged.

- `reenergyse-core::library` — 4550-line `library.rs` split into
  `library/` using nine multi-`impl Library` block files
  (`blobs`, `versions`, `documents`, `folders`, `archive`,
  `import`, `derived`, `maintenance`, plus `mod.rs` and
  `tests.rs`). The `Library` struct itself is unchanged.
- `ui/src/styles.css` — 2745-line stylesheet split into 19
  per-concern files under `styles/`, with the original
  `styles.css` reduced to an `@import` entry. Vite resolves at
  build time so the production CSS bundle is byte-identical.
- `ui/src/App.tsx` — 3454 lines reduced to 2317 by moving the
  eight stateless sub-components (`WelcomeEmpty`, `SidebarItem`,
  `FolderTree`, `FolderRow`, `DocumentList`, `DocumentGrid`,
  `ArchiveList`, `DocumentListSkeleton`, `TypeIcon`) and pure
  helpers (`sortDocuments`, `loadSortPref`, `buildFolderTree`,
  `prettyType`, `prettyDate`, `formatBytes`) into
  `components/AppSubviews.tsx`.
- `reenergyse-device/src/ssh.rs` (1450 lines) split into
  `ssh/{mod,handler,io,device_impl}.rs`. The five new
  `sftp_err` classifier tests from the rMPP fix come along in
  `io.rs`.
- `reenergyse-render/src/lib.rs` (1041 lines) split into
  `lib.rs` (public API + cache-busting constants), `dims.rs`,
  `strokes.rs` (v6 scene walk shared between PDF generation and
  overlay), `rm_to_pdf.rs`, `image_to_pdf.rs`, `overlay.rs`.
- `reenergyse-app/src/ocr_commands.rs` (1259 lines) split into
  `ocr_commands/{mod,ollama,transcribe,export_md,publish}.rs`
  with the shared `TRANSCRIPT_PATH` constant in `mod.rs`.

Hook extraction inside `App()` and a split of `commands.rs` are
deliberately left for a future pass — `App()` needs browser-side
verification of useState/useEffect ordering, and `commands.rs`
has feature deltas from upstream (no `pick_export_directory`, no
image/Word drag-import, no `find_libreoffice`) that mean a
banner-aligned split would land different sets in different
files; doing it cleanly is feature work, not pure refactor.

## [1.0.3] — 2026-05-17

### Added

- **Sortable document list**: clicking any column header (Title, Type,
  Size, Pages, Synced) sorts the list; clicking again reverses the
  direction. The active column is highlighted and marked with ↑ / ↓.
  The choice persists across navigation and app restarts via
  `localStorage`.

## [1.0.2] — 2026-05-17

Fork release. Renamed from **reHydrate** to **reEnergyse**
(see the main [`README.md`](../README.md) for attribution). Adds full
reMarkable Paper Pro compatibility and fixes keychain persistence.
No on-disk format changes; libraries created by reHydrate 1.0.x are
fully compatible.

### Added

- **Empty tablet Trash** command in the command palette: purges
  soft-deleted documents from the device without a full wipe.

### Fixed

- **reMarkable Paper Pro sync**: the RMPP firmware's SFTP server
  returns `"No such file"` for missing entries rather than the
  `"NoSuchFile"` enum token the rM2 uses. Without this string in
  `sftp_err()`, PDF documents with no page-subdirectory were
  classified as errors and skipped during every sync.
- **reMarkable Paper Pro sync**: soft-deleted (`"deleted": true`)
  metadata entries accumulated on the RMPP were surfaced as sync
  errors. They are now filtered out in `list_documents()`.
- **Keychain persistence**: the `keyring` crate was declared without
  a platform-backend feature (`keyring = "3"` with no features),
  causing it to use an in-memory mock store. Passwords appeared to
  save within a session but were lost on every restart. Fixed by
  adding `features = ["apple-native"]`.
- **Device reachability**: the USB-ethernet probe had the tablet
  address hardcoded rather than reading from `SshConfig`.

## [1.0.1] — 2026-05-15

Patch release on the v1.0 line. Bug fixes, hardening, and dependency
bumps that landed against `main` since `v1.0.0`. No on-disk format
changes; no user-facing behavioural changes outside the fixes below.
The macOS bundle is still Apple-Silicon-only, still unsigned, and
still requires the right-click → Open dance on first launch.

### Fixed

- **Sync (push side)**: `delete_document_tree` failures now propagate
  to the sync result so a failed folder delete stays queued and is
  retried on the next push, rather than being silently swallowed
  (#23).
- **Sync (pull side)**: `record_version` on an archived document is
  rejected at the boundary, closing a race where a pull mid-archive
  could resurrect a soft-deleted doc (#31).
- **Device layer**: `put_document_tree` is now a true replace —
  stale tablet-side entries are removed when the library-side tree
  shrinks, so a folder rename + child-removal in one push no longer
  leaves orphan tablet entries (#22).
- **Device layer**: SFTP entry names containing path separators or
  parent references are rejected at the boundary instead of being
  treated as leaf names (#33).
- **Core (blob store)**: `import_file` failures now unlink the
  staged blob, so an interrupted import does not leak a partial
  file under the blob fanout (#39).
- **Core (blob store)**: blob-fanout ancestor directories are
  fsynced up to the blob root after a write, so a crash between
  rename and parent-dir fsync cannot leave a blob that exists on
  disk but is invisible after reboot (#30).
- **Core (library)**: `library.json` is written atomically via a
  tempfile + rename rather than truncated-in-place, so a crash mid-
  write cannot leave a zero-byte stamp file (#32).
- **rm-parser**: v3–v5 length-prefixed buffers cap their
  preallocation, closing a parser-DoS where a hostile `.rm` file
  could request gigabyte allocations from a 32-bit length field
  (#34).
- **rm-parser**: unknown `SceneItemType` subtypes are tolerated as
  forward-compat skips rather than hard parse errors, so newer
  tablet firmwares do not brick the import path (#35).
- **App (IPC)**: `open_library` is allowlisted against the picker,
  the recents list, and the default-library path, so a renderer
  compromise cannot ask the host to open an attacker-controlled
  directory as a library (#36).
- **App (import)**: dropped-file size is preflighted before the
  bytes are read into memory, so a 5 GiB drag-and-drop is rejected
  cheaply rather than after an OOM (#24).
- **UI**: a `refreshLibrary` request that arrives while another is
  in flight is now queued (one pending slot) instead of being
  dropped, so a sync-completion event during a manual refresh no
  longer leaves the library view stale (#38).
- **UI**: Tauri event listeners unbind cleanly when their owning
  component unmounts before the `listen()` promise resolves,
  closing a leak where a long-running listener kept a reference to
  a discarded component (#37).
- **UI**: three v1.0.0 UX dead-ends are unblocked (move-to-folder
  affordance, empty-state guidance, and one settings-tab focus bug)
  (PR #16).

### Changed

- **CI**: the supply-chain audit job (`cargo audit` + `cargo deny
  check`) is now a hard gate on `main`. A new advisory landing on a
  transitive dep fails the build instead of producing a yellow warn
  in the log (#19). The triage process is documented in
  `.cargo/audit.toml` and `deny.toml`.
- **Tests**: pull-side and push-side reconciliation now have
  coverage at the sync layer (#17). No production-code changes;
  these tests pin behaviour that was previously asserted only
  end-to-end.

### Dependencies

- `thiserror` 1.0.69 → 2.0.18 (#29)
- `sha2` 0.10.9 → 0.11.0 (#28)
- `imageproc` 0.25.1 → 0.26.2 (#27)
- `fs4` 0.9.1 → 1.1.0 (#26)
- `tokio` 1.52.2 → 1.52.3 (#15)
- `rusqlite` 0.32.1 → 0.39.0 (#14)
- `directories` 5.0.1 → 6.0.0 (#13)
- `actions/checkout` 4 → 6 (#10)
- `actions/setup-node` 4 → 6 (#9)
- `actions/upload-artifact` 4 → 7 (#7)
- `actions/attest-build-provenance` 2 → 4 (#8)
- `tauri-apps/tauri-action` 0.5.20 → 0.6.2 (#6)

### Release engineering

- `build.sh` now removes stale `rw.*.dmg` interstitials from
  `bundle/macos` before invoking the Tauri bundler, and asserts the
  expected `.dmg` exists and passes `hdiutil verify` before
  reporting success. Previously a `bundle_dmg.sh` failure could
  leave its temporary image inside the source folder, which then
  caused the next bundle to try copying its own growing tempfile
  into itself (#54).
- The release workflow now runs the same gates as CI
  (`cargo fmt --check`, `clippy -D warnings`, workspace tests,
  `cargo audit --deny warnings`, `cargo deny check`, UI typecheck
  + lint + build) as a preflight job before the Tauri build, and
  asserts that the tag version matches `Cargo.toml`,
  `tauri.conf.json`, `ui/package.json`, `ui/package-lock.json`,
  and a matching `CHANGELOG.md` section. The release fails
  loudly if any of those drift, instead of falling back to a
  generic body (#55).


## [1.0.0] — 2026-05-11

First stable release. The goal of v1.0 was to ship the audit cleanups
the v0.9.x line accumulated and to land enough of the
"organise-your-library" UI for daily use against a reMarkable 2.

### Added

- **Folders, end-to-end.** Create folders and subfolders from the
  sidebar; drag-reorder rows in the sidebar (local-only ordering, not
  pushed to the device); move documents into folders by drag-and-drop,
  by a new "Move to folder…" item in the three-dot menus, or in bulk
  from the selection bar. The "Move to folder…" picker also has an
  inline "+ New folder here…" affordance so common workflows don't
  dead-end in cancel-create-retry.
- **Drag PDFs and EPUBs from Finder / Explorer onto the window** to
  import. A full-window overlay shows the drop zone; bytes travel
  over IPC into a tempfile and through the existing import path. Cap
  is 512 MiB per file.
- **Render typed text** in v6 notebook PDFs. Until now the renderer
  only emitted ink strokes; typed text on a page was silently
  dropped from the export. Now it lands as Helvetica at the recorded
  position.
- **Respect erased strokes and hidden layers** when rendering
  notebooks. A stroke the user erased on the tablet no longer
  reappears in the exported PDF; layers toggled off on the tablet
  are skipped.
- **Retry button on a failed sync**, plus a warning card for non-fatal
  sync issues (e.g. `xochitl restart` failed — files landed, the
  tablet's UI just needs a reboot to pick them up).
- **Toast warnings** for keyring write failures (Linux without
  secret-service) and legacy-format notebook fallbacks (v3 / v5
  `.rm` files that fall back to thumbnail previews).
- **OCR via a user-provided Ollama daemon.** "Convert to text…" on
  any document renders every `.rm` page to PNG, ships it to
  Ollama's `/api/generate`, and stores the transcript as a derived
  artefact attached to the document's current version. The
  Settings modal's *Ollama* tab lets the user point at a local or
  remote Ollama (default `http://localhost:11434`) and pick from
  the curated `qwen3.5:4b` (default, fast) / `qwen3.5:9b` (sharper
  at cursive + math) options, or supply a custom model tag.
  Qwen 3.5 is Ollama's current unified vision-language family
  (released ~one month before v1.0.0) and outperforms the older
  Qwen3-VL / Qwen2.5-VL lines on OCRBench (93.1%) and
  OmniDocBench1.5 (90.8%) — both directly relevant to the
  handwritten-notebook workload. Test Connection probes
  `/api/tags` and reports which models are pulled. Background
  progress is shown in a floating chip; the result lands in the
  Transcript drawer with Save-as-`.txt` / Save-as-`.md` actions.
- **Auto-OCR at startup.** Optional toggle in Settings → Ollama.
  When enabled, every notebook without an existing transcript is
  transcribed sequentially after the app opens. Silently skips
  when Ollama is unreachable (no nagging at launch); per-doc
  failures don't abort the sweep; the progress chip shows
  "(N of M)" batch progress and × cancels the whole queue. Off
  by default — opt-in keeps first-run users from unexpected
  network traffic.
- **Publish transcripts as drafts to Ghost or WordPress.** The
  Transcript drawer's "Publish to Ghost" / "Publish to WordPress"
  buttons convert the Markdown transcript to HTML and POST it
  to the configured CMS as a draft. Credentials live in the OS
  keychain; the *Publishing* tab in Settings handles entry, test
  connection, and forget. Every request routes through a
  host-pinned `RestrictedAgent` with redirects disabled, so a
  hijacked CMS endpoint can't redirect transcript content
  anywhere else.
- **Tabbed Settings modal.** New gear icon in the toolbar (and
  "Settings…" entry in the menu) opens a single modal with two
  tabs: Ollama (OCR) and Publishing. Failed OCR / publish actions
  auto-open the relevant tab with an explanatory banner instead
  of dead-ending the user on a raw error toast.
- `LICENSE-MIT` and `LICENSE-APACHE` at the repo root and a new
  `SECURITY.md` documenting the v1.0 threat model.

### Changed

- **Tauri webview `devtools` is disabled in release builds.** Dev
  builds still expose F12 / Cmd+Opt+I for local debugging; the
  release workflow builds with `--no-default-features` so end users
  can't open the inspector.
- **Manifest path validation** now rejects control characters,
  trailing dots/spaces, Windows reserved names (`CON`, `PRN`, etc.),
  and NTFS alternate-data-stream colons. The export-filename
  sanitiser applies the same rules so a doc titled `CON` exports as
  `doc-CON-…` instead of failing silently on Windows.
- **Document cache keys** now include the full content hash and the
  document UUID. The previous 12-char hash prefix was inside
  birthday-collision range; a malicious device could craft two
  documents that collide in the cache.
- **`update_last_seen_manifest` retries on transient SQLite errors**
  with backoff before propagating, so a momentary busy-lock doesn't
  leave the next push silently overwriting tablet-side edits.
- **Single xochitl restart per push session** instead of one per
  document. A multi-doc push no longer blanks the tablet UI N times.
  If the restart fails, the sync completes successfully but a
  warning surfaces in the UI.
- **GC clock-skew guard**: blobs whose filesystem mtime appears to
  be in the future relative to wall-clock now are kept rather than
  deleted, so an NTP backwards-jump can't sweep recent blobs.

### Fixed

- `import_dropped_file` is now size-capped at 512 MiB, matching the
  cap that already protected SFTP-side reads.
- `Library::reorder_folder` rejects cycles in a single transaction
  and the UI short-circuits descendant drops in the folder picker.

### Security

See `SECURITY.md` for the full v1.0 threat model. Summary: SSH host-
key verification remains TOFU-without-pinning (USB-cabled threat
model); credentials live in the OS keyring; logs are size-capped and
rotated; CSP locks `script-src` to `'self'`; no HTTP egress in any
business crate, enforced by an integration test.

## [0.9.1] — 2026-05-10

Hotfix release. The macOS bundles in `v0.9.0` are unlaunchable on
Apple Silicon: ship `v0.9.1` instead.

### Fixed

- **macOS bundle was structurally inconsistent and would not
  launch on Apple Silicon** (`reEnergyse_0.9.0_aarch64.dmg`,
  `reEnergyse_0.9.0_x64.dmg`). The Mach-O executable was
  linker-signed (mandatory on Apple Silicon — the linker stamps an
  ad-hoc signature on the binary) and that signature claimed the
  bundle had sealed resources. But Tauri's bundler with
  `signingIdentity: null` did not run a follow-up `codesign` on
  the bundle as a whole, so `Contents/_CodeSignature/CodeResources`
  was missing and `codesign -dv` reported `Sealed Resources=none`.
  The kernel rejected the signature mismatch at load time and
  macOS surfaced this as a misleading **"App is damaged and can't
  be opened"** error. Right-click → Open and `xattr -d
  com.apple.quarantine` did not help — the binary genuinely
  refused to load.

  Fix: set `signingIdentity: "-"` in `tauri.conf.json`. The `"-"`
  value tells Tauri (via `codesign`) to apply a real ad-hoc
  signature to the whole bundle, not just the binary. The result
  is a self-consistent ad-hoc bundle that passes the kernel's
  signature check at launch. Gatekeeper still warns on first run
  (no Developer ID), and the right-click → Open dance is still
  the documented workaround for that — but the app actually
  launches.


## [0.9.0] — 2026-05-10

> **⚠️ Do not use the v0.9.0 macOS bundles.** They will not launch
> on Apple Silicon (and may misbehave on Intel). See `v0.9.1`
> above for the fix. Linux and Windows builds are unaffected.


First public release. Feature-complete for the sync + library use case
the project set out to solve; bundles ship unsigned, full code-signing
is deferred to `1.0.0`.

### Sync (USB)

- Pull from a reMarkable 2 over USB-SSH, into a content-addressed blob
  store with one stored copy per distinct file content. The same notebook
  template across 200 documents costs ~80 KB on disk.
- Push library-side edits back to the tablet: rename, move-between-folders,
  archive (soft-delete). Each push diffs against the device manifest so
  unchanged files transfer zero bytes.
- Two-way sync that runs pull then push under one transaction, with a
  pre-flight plan that shows the user exactly what will move before
  they hit `Start`.
- Live per-document progress in the sync drawer; the toolbar `StatusPill`
  shows a `Syncing…` chip while a sync is in flight, so closing the
  drawer doesn't lose visibility.

### Library

- Content-addressed blob store: every distinct file is stored once by
  SHA-256, so duplicates across documents and versions are free.
- Full version history: every change to every document is captured as
  a new version with a parent pointer, optional human note, byte-level
  diff against the parent, and one-click restore.
- Archive with restore: archived documents disappear from the library
  view and from the tablet on next sync, but every prior version is
  retained; restore brings them back.
- Permanent purge from archive: drops every saved version of a document
  (gated by an explicit confirm).
- Folder tree mirroring the tablet's hierarchy. Drag-and-drop moves
  documents between folders or into the archive; spring-loaded folders
  expand under a hovering drag.
- Multi-library support: switch between per-tablet libraries from a
  toolbar dropdown without restarting the app. The recents list stays
  sticky across launches.

### Import + export

- Import any PDF or EPUB via a server-side native picker (renderer
  cannot supply arbitrary paths; audit fix H6). The imported file
  uploads to the tablet on the next sync.
- Export any version of any document back to disk via the history
  drawer, again through a server-side picker.

### Health

- Library health check (`Verify`) reports manifest integrity, missing
  blobs, and orphan blobs at a glance.
- Garbage-collect orphan blobs (`Clean up unused files`) with a
  confirmation dialog explaining the operation.

### UX

- Onboarding (plug in tablet → open library) on first launch; auto-
  advances when the tablet is detected.
- Quick Look popover (Space) with thumbnail and metadata. Follows
  ↑/↓ navigation while open, mirroring macOS Finder.
- Command palette (⌘K) with fuzzy match across actions, views, folders,
  and documents.
- Search-this-view (⌘F) with live filter.
- Drag-and-drop with multi-selection batch support; custom drag-image
  showing the count.
- Keyboard navigation: arrow keys for the focus cursor, Enter to open,
  F2 to rename, ⌘⌫ to bulk-archive, Esc to close any dialog/drawer.
- View persistence: the last view (`All Documents` / `Pending Sync` /
  `Notebooks` / etc.) and viewMode (list vs. grid) survive across
  launches.
- Per-document menu in both list and grid views (Open in viewer,
  Rename…, Show history, Move to Archive).
- Toast system with optional `Undo` action on archive + move.
- Cheatsheet (`?`) listing every keyboard shortcut.

### Privacy

- No telemetry, no analytics, no auto-update check on launch — the app
  makes zero network calls until the user takes an explicit action.
- The only network destination the app contacts is the tablet at
  `10.11.99.1` over USB-SSH (russh + russh-sftp).
- Tablet password persists in the OS keychain (Keychain on macOS,
  Secret Service on Linux, Credential Manager on Windows).
- Locked Tauri capability surface: no `tauri-plugin-http`, no
  `tauri-plugin-shell` for arbitrary commands, content-security-policy
  set to `default-src 'self'; img-src 'self' data: blob:; …`.
- An automated CI check (`tests-integration/tests/no_egress.rs`)
  asserts that no Rust crate in the workspace transitively depends on
  any general-purpose HTTP client (`reqwest`, `ureq`, `isahc`, `surf`,
  `hyper-tls`, `hyper-rustls`, `awc`). The privacy invariant is
  enforced in code, not just documented.

### Engineering

- 38 workspace tests (29 in `reenergyse-core`, 3 in `reenergyse-sync`,
  2 in `reenergyse-device`, 4 integration including the egress
  invariants).
- CI runs `cargo fmt --check`, `cargo clippy --workspace
  --all-targets -- -D warnings`, the workspace test suite, and a
  cross-platform UI build on every push.
- Release workflow fans out to four runners (macOS Intel, macOS Apple
  Silicon, Linux, Windows) and attaches `.dmg` / `.AppImage` / `.deb`
  / `.msi` bundles to a draft GitHub Release.

### Known gaps

- **Bundles are unsigned.** macOS users see a Gatekeeper warning on
  first launch (right-click → Open clears it); Windows users see
  SmartScreen ("Run anyway"). Code-signing config in `tauri.conf.json`
  is documented in the original `PACKAGING.md` and wired up to take effect once
  signing secrets are added to the release workflow. Targeted for
  `v1.0.0`.
- **No auto-update.** The design says auto-update should be opt-in;
  not implemented for this release.
- **`reenergyse-app` IPC layer has no test suite.** Other crates are
  well-covered; the IPC commands are exercised by manual smoke runs.
  Adding an IPC test harness is on the `1.0.0` punch list.

