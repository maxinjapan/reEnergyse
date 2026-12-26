use std::path::PathBuf;
use std::sync::Arc;

use reenergyse_core::Manifest;
use serde::Serialize;
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_dialog::DialogExt;

use crate::render_export::{render_export_bytes, sanitize};
use crate::state::AppState;
use crate::util::{err, lib_arc};

/// Path bundle returned by [`prepare_export_pdf`]. The `file` is the
/// staged document — the path the JS side hands to
/// `@crabnebula/tauri-plugin-drag`'s `startDrag`. The `icon` is the
/// drag preview image the plugin requires; we stage the app's 32×32
/// PNG once into the export cache root so the renderer can pass a
/// real filesystem path even though the icon lives inside the
/// macOS app bundle at build time.
#[derive(Serialize)]
pub struct ExportDragPaths {
    pub file: PathBuf,
    pub icon: PathBuf,
}

#[derive(Serialize)]
pub struct ExportResult {
    pub path: PathBuf,
    pub file_count: usize,
}

/// Bytes for the 32×32 app icon, copied into the export cache at
/// first use so the drag-source plugin has a stable filesystem path
/// for the drag preview. Bundled at build time so a corrupted /
/// missing bundle resource doesn't break the drag.
const EXPORT_DRAG_ICON_PNG: &[u8] = include_bytes!("../../icons/32x32.png");

/// Stage a document on disk under a clean, human-friendly filename
/// so the renderer can hand the path to `tauri-plugin-drag` and the
/// OS sees a real file dropping onto the Desktop (or Finder, Mail,
/// etc.). All rendering goes through the shared
/// `render_export_bytes` pipeline (annotated PDF / verbatim EPUB /
/// rendered notebook — same output as the bulk exporter).
///
/// The staging file lives inside a per-key directory so the filename
/// itself is the clean, dropped-as-is name — Finder will land
/// "My Notes.pdf" rather than the hash-suffixed cache name. The
/// directory is the unit of cache-busting:
/// `~/.cache/reenergyse/export/{document_id}-{key}/{visible_name}.{ext}`.
///
/// Idempotent and safe to call from a hover handler: a cache hit
/// returns the existing paths without re-rendering. The renderer
/// pre-warms on `onMouseEnter` so dragstart is usually instant.
#[tauri::command]
pub async fn prepare_export_pdf(
    document_id: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<ExportDragPaths, String> {
    let lib = lib_arc(&state).await?;
    let docs = lib.list_documents().map_err(err)?;
    let doc = docs
        .iter()
        .find(|d| d.document_id == document_id)
        .ok_or_else(|| format!("document {document_id} not in library"))?;
    let manifest_bytes = lib.read_blob(&doc.current_manifest).map_err(err)?;
    let manifest = Manifest::from_canonical_json(&manifest_bytes).map_err(err)?;

    let export_root = directories::ProjectDirs::from("app", "reenergyse", "reEnergyse")
        .map(|d| d.cache_dir().to_path_buf())
        .ok_or_else(|| "no cache directory on this platform".to_string())?
        .join("export");

    let safe_name = sanitize(&doc.visible_name);

    // Resolve the staging path from metadata alone, so a hot cache hit
    // returns without reading a large blob or re-rendering a notebook —
    // that's what keeps the hover-prefetch useful for macOS' short drag
    // gesture window. Extension is allow-listed to {pdf, epub} (audit
    // fix H8 — a crafted manifest can't extend the dropped filename to
    // e.g. `.command`).
    let body = manifest
        .files
        .iter()
        .find(|f| f.path.ends_with(".pdf") || f.path.ends_with(".epub"));
    let (ext, key) = match body {
        // EPUB is copied verbatim; its content hash is a sufficient key.
        Some(b) if b.path.ends_with(".epub") => ("epub", b.sha256.as_str().to_string()),
        // PDFs composite their `.rm` annotation layers, and notebooks are
        // rendered from ink — for both, the output depends on the whole
        // manifest (ink + metadata) and on the renderer version, so the
        // key is `{manifest_hash}-{EXPORT_LAYOUT_VERSION}`. (The old
        // body-hash key couldn't see `.rm` ink changes, so an annotated
        // PDF was cached — and dragged out — as the bare source.)
        _ => (
            "pdf",
            format!(
                "{}-{}",
                doc.current_manifest.as_str(),
                reenergyse_render::EXPORT_LAYOUT_VERSION,
            ),
        ),
    };

    // Per-document staging dir: the filename inside is the clean
    // human name, so OS drop targets see "My Notes.pdf" rather than
    // a hash-suffixed cache file. Directory name carries the
    // content key (so a stale entry can't shadow a refreshed one
    // from a different document or manifest).
    let staging_dir = export_root.join(format!("{document_id}-{key}"));
    let staging_path = staging_dir.join(format!("{safe_name}.{ext}"));

    if !staging_path.exists() {
        // Rendering parses `.rm` ink and rewrites PDFs — CPU-bound, so it
        // runs on a worker thread and the hover-prefetch doesn't stall
        // the async runtime.
        let render_doc_id = doc.document_id.clone();
        let render_visible_name = doc.visible_name.clone();
        let render_manifest = manifest.clone();
        let render_lib = Arc::clone(&lib);
        let rendered = tauri::async_runtime::spawn_blocking(move || {
            render_export_bytes(
                &render_doc_id,
                &render_visible_name,
                &render_manifest,
                true,
                &render_lib,
            )
        })
        .await
        .map_err(err)??;

        if rendered.legacy_fallback {
            // Same legacy-format warning open_document emits — keep the
            // user-visible signal consistent across the two entry points.
            let _ = app.emit(
                "document:legacy-format-warning",
                format!(
                    "\"{}\" uses an older notebook format. The export falls \
                     back to lower-resolution thumbnails. Sync the tablet to upgrade the \
                     notebook to the current format.",
                    doc.visible_name
                ),
            );
        }

        std::fs::create_dir_all(&staging_dir).map_err(err)?;
        // Write atomically: a same-dir tempfile + rename means the
        // OS never sees a partially-written staging file even if the
        // renderer crashes mid-write. Critical because the drag
        // gesture can fire immediately after this command resolves;
        // a half-written PDF would surface as a corrupt drop.
        let mut tmp = tempfile::NamedTempFile::new_in(&staging_dir).map_err(err)?;
        use std::io::Write;
        tmp.write_all(&rendered.bytes).map_err(err)?;
        tmp.persist(&staging_path)
            .map_err(|e| format!("persist staging file: {e}"))?;
    }

    // Stage the drag-preview icon once per export-cache root. The
    // plugin requires a filesystem path for the icon (its NSImage
    // initializer reads from disk on macOS); the app's PNG icon
    // ships compiled into the binary, so we materialise it next to
    // the staged document on demand. Cheap (1 KB write) and only
    // happens on first export per cache root.
    let icon_path = export_root.join(".drag-icon.png");
    if !icon_path.exists() {
        std::fs::create_dir_all(&export_root).map_err(err)?;
        let mut tmp = tempfile::NamedTempFile::new_in(&export_root).map_err(err)?;
        use std::io::Write;
        tmp.write_all(EXPORT_DRAG_ICON_PNG).map_err(err)?;
        // Race tolerance: two parallel `prepare_export_pdf` calls
        // could both reach this branch and the second persist would
        // overwrite the first; that's fine because the icon bytes
        // are identical. `persist` clobbers on Unix anyway.
        tmp.persist(&icon_path)
            .map_err(|e| format!("persist drag icon: {e}"))?;
    }

    Ok(ExportDragPaths {
        file: staging_path,
        icon: icon_path,
    })
}

/// Export a version's file tree under a user-picked directory, into
/// a freshly-created subdirectory named like
/// `<visible_name>-v<version_id>-<observed_at>`. Returns the full path
/// that was written and the number of files in it, or `None` if the
/// user cancelled the directory picker.
///
/// Audit fix H7: the destination is chosen via a server-side folder
/// picker so the renderer can't direct writes into
/// `~/Library/LaunchAgents` or similar.
#[tauri::command]
pub async fn export_version(
    app: AppHandle,
    version_id: i64,
    state: State<'_, AppState>,
) -> Result<Option<ExportResult>, String> {
    let lib = lib_arc(&state).await?;

    let entry = lib.get_version(version_id).map_err(err)?;
    let manifest_bytes = lib.read_blob(&entry.manifest_hash).map_err(err)?;
    let manifest = Manifest::from_canonical_json(&manifest_bytes).map_err(err)?;

    let app_for_pick = app.clone();
    let title = format!("Export \"{}\" v{} to…", manifest.visible_name, version_id);
    let picked = tauri::async_runtime::spawn_blocking(move || {
        app_for_pick
            .dialog()
            .file()
            .set_title(&title)
            .blocking_pick_folder()
    })
    .await
    .map_err(err)?;

    let Some(dest_path) = picked else {
        return Ok(None);
    };
    let dest_dir = dest_path
        .into_path()
        .map_err(|e| format!("could not resolve picked folder: {e}"))?;

    let safe_name = sanitize(&manifest.visible_name);
    let safe_ts = entry
        .observed_at
        .replace([':', 'T'], "-")
        .trim_end_matches('Z')
        .to_string();
    let dir_name = format!("{safe_name}-v{version_id}-{safe_ts}");
    let target = dest_dir.join(&dir_name);

    if target.exists() {
        return Err(format!(
            "{} already exists; refusing to overwrite",
            target.display()
        ));
    }

    lib.reconstruct(version_id, &target).map_err(err)?;

    Ok(Some(ExportResult {
        path: target,
        file_count: manifest.files.len(),
    }))
}
