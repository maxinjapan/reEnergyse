use std::path::PathBuf;

use reenergyse_core::{
    ArchiveReason, ArchivedDocument, DocumentSummary, Manifest, VersionEntry,
};
use reenergyse_device::Device;
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_opener::OpenerExt;

use crate::render_export::{render_export_bytes, sanitize};
use crate::state::AppState;
use crate::util::{err, lib_arc};

#[tauri::command]
pub async fn list_documents(state: State<'_, AppState>) -> Result<Vec<DocumentSummary>, String> {
    let lib = lib_arc(&state).await?;
    lib.list_documents().map_err(err)
}

#[tauri::command]
pub async fn list_archived(state: State<'_, AppState>) -> Result<Vec<ArchivedDocument>, String> {
    let lib = lib_arc(&state).await?;
    lib.list_archived().map_err(err)
}

/// Rename a live document. Writes the new title into `.metadata`'s
/// `visibleName` and records a new version, so the tablet picks up
/// the rename on the next push.
#[tauri::command]
pub async fn rename_document(
    document_id: String,
    new_name: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let lib = lib_arc(&state).await?;
    lib.rename_document(&document_id, &new_name).map_err(err)?;
    Ok(())
}

/// Move a live document into a different folder (or to root if
/// `parentId` is None). Records a new version so the change propagates to
/// the device on the next push.
#[tauri::command]
pub async fn move_document(
    document_id: String,
    parent_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let lib = lib_arc(&state).await?;
    lib.move_document(&document_id, parent_id.as_deref())
        .map_err(err)?;
    Ok(())
}

/// Soft-delete a live document — moves it to the archive with reason
/// "local". Versions are kept so it can be restored.
#[tauri::command]
pub async fn archive_document(
    document_id: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let lib = lib_arc(&state).await?;
    lib.archive_document(&document_id, ArchiveReason::Local)
        .map_err(err)
}

/// Restore an archived document to the live listing.
#[tauri::command]
pub async fn unarchive_document(
    document_id: String,
    state: State<'_, AppState>,
) -> Result<DocumentSummary, String> {
    let lib = lib_arc(&state).await?;
    lib.unarchive_document(&document_id).map_err(err)
}

/// Permanently delete an archived document. Drops the version log so blobs
/// become orphans; run garbage_collect to reclaim disk.
///
/// If the device is connected, also hard-deletes the document from the
/// device file system. This prevents a locally-archived doc that was pushed
/// with `deleted: true` (and is therefore still sitting in the tablet's
/// Trash) from being re-downloaded on the next sync and reappearing in the
/// "Tablet Trash" view. The device call is best-effort: if the device is
/// not connected, or the file is already gone, the local purge still
/// succeeds and no error is surfaced.
#[tauri::command]
pub async fn purge_archived_document(
    document_id: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let lib = lib_arc(&state).await?;
    lib.purge_archived_document(&document_id).map_err(err)?;

    // Best-effort immediate device cleanup. If it succeeds, clear the
    // queue entry so the pull engine doesn't redundantly retry. If the
    // device is unreachable or the call fails, the queue entry remains
    // and execute_pull will delete the file on the next sync.
    let guard = state.device.lock().await;
    if let Some(dev) = guard.as_ref() {
        match dev.delete_document_tree(&document_id).await {
            Ok(()) => {
                tracing::info!(uuid = %document_id, "purge_archived_document: removed from device");
                let _ = lib.dequeue_device_deletion(&document_id);
            }
            Err(e) => {
                tracing::debug!(
                    uuid = %document_id,
                    error = %e,
                    "purge_archived_document: immediate device cleanup failed, queued for next sync"
                );
            }
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn get_history(
    document_id: String,
    state: State<'_, AppState>,
) -> Result<Vec<VersionEntry>, String> {
    let lib = lib_arc(&state).await?;
    lib.get_history(&document_id).map_err(err)
}

#[tauri::command]
pub async fn set_version_note(
    version_id: i64,
    note: Option<String>,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let lib = lib_arc(&state).await?;
    lib.set_version_note(version_id, note.as_deref())
        .map_err(err)
}

/// Return a base64 data-URL for the document's first-page thumbnail, or
/// `None` if the manifest has no `.thumbnails/*.png` page (rare for
/// pulled docs; possible for fresh imports that haven't been synced
/// yet). The data-URL form lets the webview show the PNG without a
/// custom asset-protocol capability — and thumbnails are typically
/// 5–50 KB so the IPC payload stays small.
#[tauri::command]
pub async fn document_thumbnail(
    document_id: String,
    state: State<'_, AppState>,
) -> Result<Option<String>, String> {
    use base64::{engine::general_purpose::STANDARD, Engine as _};

    let lib = lib_arc(&state).await?;
    let docs = lib.list_documents().map_err(err)?;
    let doc = docs
        .iter()
        .find(|d| d.document_id == document_id)
        .ok_or_else(|| format!("document {document_id} not in library"))?;
    let manifest_bytes = lib.read_blob(&doc.current_manifest).map_err(err)?;
    let manifest = Manifest::from_canonical_json(&manifest_bytes).map_err(err)?;

    let mut thumbs: Vec<_> = manifest
        .files
        .iter()
        .filter(|f| f.path.ends_with(".png") && f.path.contains(".thumbnails"))
        .collect();
    if thumbs.is_empty() {
        return Ok(None);
    }
    thumbs.sort_by(|a, b| a.path.cmp(&b.path));
    let bytes = lib.read_blob(&thumbs[0].sha256).map_err(err)?;
    Ok(Some(format!(
        "data:image/png;base64,{}",
        STANDARD.encode(&bytes)
    )))
}

/// Materialise a document's content into a cache directory and open it
/// with the OS's default viewer. PDFs get their `.rm` annotation layers
/// composited on top (matching what every export path produces — an
/// earlier version wrote the bare source PDF here, so "Open" showed a
/// different document than a drag-out). EPUBs are written verbatim.
/// Notebooks are rendered from ink, falling back to stitched thumbnail
/// PNGs when the ink can't be parsed.
#[tauri::command]
pub async fn open_document(
    document_id: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<PathBuf, String> {
    let lib = lib_arc(&state).await?;
    let docs = lib.list_documents().map_err(err)?;
    let doc = docs
        .iter()
        .find(|d| d.document_id == document_id)
        .ok_or_else(|| format!("document {document_id} not in library"))?;
    let manifest_bytes = lib.read_blob(&doc.current_manifest).map_err(err)?;
    let manifest = Manifest::from_canonical_json(&manifest_bytes).map_err(err)?;

    let cache_root = directories::ProjectDirs::from("app", "reenergyse", "reEnergyse")
        .map(|d| d.cache_dir().to_path_buf())
        .ok_or_else(|| "no cache directory on this platform".to_string())?
        .join("open");
    std::fs::create_dir_all(&cache_root).map_err(err)?;
    let safe_name = sanitize(&doc.visible_name);

    // Resolve the cache path from metadata alone so a hot open doesn't
    // read blobs or render anything. Extension is allow-listed to
    // {pdf, epub} (audit fix H8 — a crafted manifest can't land a
    // `.command` file that LaunchServices would execute). Keys carry the
    // document_id and a full content hash (never truncated — audit note
    // on birthday collisions), plus a renderer layout version for
    // anything we render:
    //
    // * EPUB — copied verbatim; the body hash is a sufficient key.
    // * PDF — annotations are composited, so the output depends on the
    //   whole manifest and the export renderer version.
    // * Notebook — rendered from ink; keyed by manifest +
    //   `PREVIEW_LAYOUT_VERSION`. The constant lives next to the
    //   renderer (not here) so the edit that changes visual output is
    //   the edit that bumps the version — the lesson from the phase-4
    //   parser regression.
    let body = manifest
        .files
        .iter()
        .find(|f| f.path.ends_with(".pdf") || f.path.ends_with(".epub"));
    let (ext, cache_key) = match body {
        Some(b) if b.path.ends_with(".epub") => ("epub", b.sha256.as_str().to_string()),
        Some(_) => (
            "pdf",
            format!(
                "{}-{}",
                doc.current_manifest.as_str(),
                reenergyse_render::EXPORT_LAYOUT_VERSION,
            ),
        ),
        None => (
            "pdf",
            format!(
                "{}-{}",
                doc.current_manifest.as_str(),
                reenergyse_render::PREVIEW_LAYOUT_VERSION,
            ),
        ),
    };
    let cache_path = cache_root.join(format!("{safe_name}-{document_id}-{cache_key}.{ext}"));

    if !cache_path.exists() {
        // Rendering is CPU-bound (ink parsing, PDF rewriting) — run it on
        // a worker thread instead of blocking the async runtime.
        let render_doc_id = doc.document_id.clone();
        let render_visible_name = doc.visible_name.clone();
        let render_manifest = manifest.clone();
        let render_lib = std::sync::Arc::clone(&lib);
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
            // Tell the user *why* the preview is fuzzy instead of
            // vector-sharp.
            let _ = app.emit(
                "document:legacy-format-warning",
                format!(
                    "\"{}\" uses an older notebook format. The preview falls \
                     back to lower-resolution thumbnails. Sync the tablet to \
                     upgrade the notebook to the current format.",
                    doc.visible_name
                ),
            );
        }
        std::fs::write(&cache_path, &rendered.bytes).map_err(err)?;
    }

    app.opener()
        .open_path(cache_path.to_string_lossy(), None::<&str>)
        .map_err(|e| format!("could not open {}: {e}", cache_path.display()))?;
    Ok(cache_path)
}
