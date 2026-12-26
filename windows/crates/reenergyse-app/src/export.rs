//! Bulk "Export All" / export-selection commands: render documents to
//! PDF/EPUB files on disk, mirroring the library's folder hierarchy.
//!
//! `export_as_pdfs` keeps a `.reenergyse-export.json` state file in the
//! target directory so unchanged documents are skipped on re-runs and
//! files for trashed/renamed documents are cleaned up.
//! `export_selected_as_pdfs` is the stateless ad-hoc variant.
//!
//! All rendering goes through `crate::render_export::render_export_bytes`
//! (the same pipeline the drag-out and open paths use) and runs on a
//! worker thread — a whole-library export must not stall the async
//! runtime that serves every other command.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use reenergyse_core::{DocumentSummary, Library};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, State};

use crate::render_export::{render_export_bytes, sanitize};
use crate::state::AppState;
use crate::util::{err, lib_arc};

#[derive(Serialize, Deserialize, Clone)]
struct ExportStateEntry {
    version_id: i64,
    path: String,
    #[serde(default)]
    include_annotations: bool,
    /// The renderer output version (`EXPORT_LAYOUT_VERSION`) this file was
    /// produced with. When the renderer changes (e.g. an annotation-overlay
    /// fix), the document's `version_id` is unchanged, so without this field
    /// the incremental skip would keep serving the stale export. Comparing
    /// it makes a renderer bump re-export exactly the affected files. Old
    /// state files predate the field and read back as "" → treated as stale.
    #[serde(default)]
    layout_version: String,
}

#[derive(Serialize, Deserialize, Default)]
struct ExportState {
    documents: HashMap<String, ExportStateEntry>,
}

#[derive(Serialize, Clone)]
pub struct ExportProgress {
    pub current: usize,
    pub total: usize,
    pub current_file: String,
}

#[derive(Serialize)]
pub struct ExportAsPdfsResult {
    pub exported: usize,
    pub skipped: usize,
    pub deleted: usize,
    /// Documents that could not be rendered/written. The run continues past
    /// individual failures (one corrupt notebook must not abort a
    /// whole-library export); failed documents are not recorded in the
    /// state file, so the next run retries them.
    pub failed: usize,
    pub target_dir: PathBuf,
}

const EXPORT_STATE_FILENAME: &str = ".reenergyse-export.json";

/// Build a mapping from folder_id to its full relative path.
fn build_folder_paths(folders: &[reenergyse_core::FolderEntry]) -> HashMap<String, String> {
    let mut paths = HashMap::new();
    let mut parents: HashMap<String, Option<String>> = HashMap::new();
    let mut names: HashMap<String, String> = HashMap::new();

    for f in folders {
        parents.insert(f.folder_id.clone(), f.parent.clone());
        names.insert(f.folder_id.clone(), sanitize(&f.visible_name));
    }

    for f in folders {
        let mut path_parts = Vec::new();
        let mut current_id = Some(f.folder_id.clone());
        // Corrupted metadata could make the parent chain loop; the seen-set
        // turns that into a truncated path instead of a hang.
        let mut seen: HashSet<String> = HashSet::new();

        while let Some(id) = current_id {
            if !seen.insert(id.clone()) {
                break;
            }
            if let Some(name) = names.get(&id) {
                path_parts.push(name.clone());
            }
            current_id = parents.get(&id).cloned().flatten();
        }

        path_parts.reverse();
        paths.insert(f.folder_id.clone(), path_parts.join("/"));
    }

    paths
}

/// The file name (no folder) a document exports under: visible name with a
/// doubled extension collapsed (a doc titled "foo.pdf" exports as
/// "foo.pdf", not "foo.pdf.pdf"), sanitized.
fn doc_file_name(doc: &DocumentSummary) -> String {
    let ext = if doc.doc_type == "DocumentType.Epub" {
        "epub"
    } else {
        "pdf"
    };
    let suffix = format!(".{ext}");
    let base_name = if doc.visible_name.to_ascii_lowercase().ends_with(&suffix) {
        &doc.visible_name[..doc.visible_name.len() - suffix.len()]
    } else {
        &doc.visible_name
    };
    format!("{}.{ext}", sanitize(base_name))
}

/// Reserve `rel_path` in `used`; on a collision (two documents with the
/// same name in the same folder — they'd silently overwrite each other)
/// disambiguate with a stable fragment of the document id. Callers iterate
/// documents in a deterministic order, so which document gets the plain
/// name is stable across runs.
fn dedup_rel_path(rel_path: String, document_id: &str, used: &mut HashSet<String>) -> String {
    // Case-insensitive: the common target filesystems (APFS, NTFS) are.
    if used.insert(rel_path.to_lowercase()) {
        return rel_path;
    }
    let id8: String = document_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(8)
        .collect();
    let deduped = match rel_path.rsplit_once('.') {
        Some((stem, ext)) => format!("{stem}-{id8}.{ext}"),
        None => format!("{rel_path}-{id8}"),
    };
    used.insert(deduped.to_lowercase());
    deduped
}

/// Deterministic export order: by name, then id as the tiebreak. Keeps
/// progress human-followable and makes collision handling stable across
/// runs.
fn sort_for_export(docs: &mut [DocumentSummary]) {
    docs.sort_by(|a, b| {
        (a.visible_name.to_lowercase(), &a.document_id)
            .cmp(&(b.visible_name.to_lowercase(), &b.document_id))
    });
}

#[tauri::command]
pub async fn export_as_pdfs(
    target_dir: String,
    root_folder_id: Option<String>,
    include_annotations: bool,
    keep_deleted: bool,
    force: bool,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<ExportAsPdfsResult, String> {
    let lib = lib_arc(&state).await?;
    // The whole run — rendering included — happens on a worker thread so a
    // multi-hundred-document export doesn't stall every other command.
    tauri::async_runtime::spawn_blocking(move || {
        export_as_pdfs_blocking(
            &app,
            &lib,
            target_dir,
            root_folder_id,
            include_annotations,
            keep_deleted,
            force,
        )
    })
    .await
    .map_err(err)?
}

fn export_as_pdfs_blocking(
    app: &AppHandle,
    lib: &Library,
    target_dir: String,
    root_folder_id: Option<String>,
    include_annotations: bool,
    keep_deleted: bool,
    force: bool,
) -> Result<ExportAsPdfsResult, String> {
    let target_path = PathBuf::from(&target_dir);

    // Read previous export state
    let state_file_path = target_path.join(EXPORT_STATE_FILENAME);
    let mut export_state: ExportState = if state_file_path.exists() {
        let content = std::fs::read_to_string(&state_file_path).map_err(err)?;
        serde_json::from_str(&content).unwrap_or_default()
    } else {
        ExportState::default()
    };

    let folders = lib.list_folders().map_err(err)?;
    let mut documents = lib.list_documents().map_err(err)?;
    sort_for_export(&mut documents);

    let folder_paths = build_folder_paths(&folders);

    // Determine the root prefix we are exporting, if any.
    let root_prefix = if let Some(ref rid) = root_folder_id {
        folder_paths.get(rid).map(|path| format!("{path}/"))
    } else {
        None
    };

    let mut to_export = Vec::new();
    let mut current_document_paths = HashMap::new();
    let mut used_paths: HashSet<String> = HashSet::new();

    for doc in documents {
        // Skip trash
        if doc.parent.as_deref() == Some("trash") {
            continue;
        }

        let mut folder_path = String::new();
        if let Some(pid) = &doc.parent {
            if let Some(p) = folder_paths.get(pid) {
                folder_path = p.clone();
            }
        }

        let is_under_root = match &root_prefix {
            Some(prefix) => {
                if folder_path == prefix.trim_end_matches('/') {
                    // Directly inside the chosen root folder → export at
                    // the target root. (An earlier version fell through
                    // strip_prefix here and kept the *full* library path,
                    // so these docs landed under a spurious nested
                    // directory replicating the folder's ancestry.)
                    folder_path = String::new();
                    true
                } else if folder_path.starts_with(prefix) {
                    folder_path = folder_path[prefix.len()..].to_string();
                    true
                } else {
                    false
                }
            }
            None => true,
        };

        if !is_under_root {
            continue;
        }

        let file_name = doc_file_name(&doc);
        let rel_path = if folder_path.is_empty() {
            file_name
        } else {
            format!("{folder_path}/{file_name}")
        };
        let rel_path = dedup_rel_path(rel_path, &doc.document_id, &mut used_paths);

        current_document_paths.insert(doc.document_id.clone(), rel_path.clone());
        to_export.push((doc, rel_path));
    }

    // Live rel_paths (lowercased) — cleanup below must never delete a file
    // that a current document owns, e.g. after a rename shuffle where an
    // old state entry's path now belongs to a different live document.
    let live_paths: HashSet<String> = current_document_paths
        .values()
        .map(|p| p.to_lowercase())
        .collect();

    let total = to_export.len();
    let mut exported = 0;
    let mut skipped = 0;
    let mut deleted = 0;
    let mut failed = 0;

    for (i, (doc, rel_path)) in to_export.into_iter().enumerate() {
        let _ = app.emit(
            "export:progress",
            ExportProgress {
                current: i + 1,
                total,
                current_file: doc.visible_name.clone(),
            },
        );

        let target_file = target_path.join(&rel_path);

        let mut needs_export = true;
        if let Some(prev) = export_state.documents.get(&doc.document_id) {
            if !force
                && prev.version_id == doc.current_version_id
                && target_file.exists()
                && prev.path == rel_path
                && prev.include_annotations == include_annotations
                && prev.layout_version == reenergyse_render::EXPORT_LAYOUT_VERSION
            {
                needs_export = false;
            }

            // If the path changed, remove the old file — unless another
            // live document now exports to that path.
            if prev.path != rel_path && !live_paths.contains(&prev.path.to_lowercase()) {
                let old_file = target_path.join(&prev.path);
                if old_file.exists() {
                    let _ = std::fs::remove_file(old_file);
                    deleted += 1;
                }
            }
        }

        if needs_export {
            // One bad document (corrupt ink, missing blob) must not abort
            // the rest of the run. Leave it out of the state file so the
            // next run retries it.
            match export_one(lib, &doc, &rel_path, &target_path, include_annotations) {
                Ok(()) => {
                    exported += 1;
                    export_state.documents.insert(
                        doc.document_id.clone(),
                        ExportStateEntry {
                            version_id: doc.current_version_id,
                            path: rel_path.clone(),
                            include_annotations,
                            layout_version: reenergyse_render::EXPORT_LAYOUT_VERSION.to_string(),
                        },
                    );
                }
                Err(e) => {
                    tracing::warn!("export failed for \"{}\": {e}", doc.visible_name);
                    failed += 1;
                }
            }
        } else {
            skipped += 1;
        }
    }

    // Clean up documents that were removed or moved to trash or out of scope.
    // When keep_deleted is true the local file is preserved (backup mode);
    // either way the entry is dropped from the state file so future runs
    // don't re-examine documents that are no longer in the library.
    let mut to_remove = Vec::new();
    for (doc_id, prev) in &export_state.documents {
        if !current_document_paths.contains_key(doc_id) {
            if !keep_deleted && !live_paths.contains(&prev.path.to_lowercase()) {
                let old_file = target_path.join(&prev.path);
                if old_file.exists() {
                    let _ = std::fs::remove_file(old_file);
                    deleted += 1;
                }
            }
            to_remove.push(doc_id.clone());
        }
    }

    for id in to_remove {
        export_state.documents.remove(&id);
    }

    // Save state
    let serialized_state = serde_json::to_string_pretty(&export_state).map_err(err)?;
    std::fs::write(&state_file_path, serialized_state).map_err(err)?;

    Ok(ExportAsPdfsResult {
        exported,
        skipped,
        deleted,
        failed,
        target_dir: target_path,
    })
}

/// Render one document and write it under `target_path/rel_path`.
fn export_one(
    lib: &Library,
    doc: &DocumentSummary,
    rel_path: &str,
    target_path: &std::path::Path,
    include_annotations: bool,
) -> Result<(), String> {
    let target_file = target_path.join(rel_path);
    if let Some(parent) = target_file.parent() {
        std::fs::create_dir_all(parent).map_err(err)?;
    }

    let manifest_bytes = lib.read_blob(&doc.current_manifest).map_err(err)?;
    let manifest = reenergyse_core::Manifest::from_canonical_json(&manifest_bytes).map_err(err)?;

    let rendered = render_export_bytes(
        &doc.document_id,
        &doc.visible_name,
        &manifest,
        include_annotations,
        lib,
    )?;

    std::fs::write(&target_file, rendered.bytes).map_err(err)?;
    Ok(())
}

/// Export a specific set of documents (by ID) to a folder, preserving the
/// library folder structure. No state file is used — every call re-exports
/// documents that have changed, making this suitable for ad-hoc selections.
#[tauri::command]
pub async fn export_selected_as_pdfs(
    target_dir: String,
    document_ids: Vec<String>,
    include_annotations: bool,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<ExportAsPdfsResult, String> {
    let lib = lib_arc(&state).await?;
    tauri::async_runtime::spawn_blocking(move || {
        let target_path = PathBuf::from(&target_dir);

        let id_set: HashSet<&str> = document_ids.iter().map(String::as_str).collect();

        let folders = lib.list_folders().map_err(err)?;
        let documents = lib.list_documents().map_err(err)?;
        let folder_paths = build_folder_paths(&folders);

        let mut to_export: Vec<_> = documents
            .into_iter()
            .filter(|d| id_set.contains(d.document_id.as_str()))
            .collect();
        sort_for_export(&mut to_export);

        let total = to_export.len();
        let mut exported = 0;
        let mut failed = 0;
        let mut used_paths: HashSet<String> = HashSet::new();

        for (i, doc) in to_export.into_iter().enumerate() {
            let _ = app.emit(
                "export:progress",
                ExportProgress {
                    current: i + 1,
                    total,
                    current_file: doc.visible_name.clone(),
                },
            );

            let folder_path = doc
                .parent
                .as_deref()
                .and_then(|pid| folder_paths.get(pid))
                .cloned()
                .unwrap_or_default();

            let file_name = doc_file_name(&doc);
            let rel_path = if folder_path.is_empty() {
                file_name
            } else {
                format!("{folder_path}/{file_name}")
            };
            let rel_path = dedup_rel_path(rel_path, &doc.document_id, &mut used_paths);

            match export_one(&lib, &doc, &rel_path, &target_path, include_annotations) {
                Ok(()) => exported += 1,
                Err(e) => {
                    tracing::warn!("export failed for \"{}\": {e}", doc.visible_name);
                    failed += 1;
                }
            }
        }

        Ok(ExportAsPdfsResult {
            exported,
            skipped: 0,
            deleted: 0,
            failed,
            target_dir: target_path,
        })
    })
    .await
    .map_err(err)?
}

#[cfg(test)]
mod tests {
    use super::{build_folder_paths, dedup_rel_path};
    use reenergyse_core::FolderEntry;
    use std::collections::HashSet;

    fn folder(id: &str, parent: Option<&str>, name: &str) -> FolderEntry {
        FolderEntry {
            folder_id: id.to_string(),
            parent: parent.map(str::to_string),
            visible_name: name.to_string(),
            sort_index: 0.0,
        }
    }

    #[test]
    fn folder_paths_nest() {
        let folders = vec![
            folder("a", None, "A"),
            folder("b", Some("a"), "B"),
            folder("c", Some("b"), "C"),
        ];
        let paths = build_folder_paths(&folders);
        assert_eq!(paths["a"], "A");
        assert_eq!(paths["b"], "A/B");
        assert_eq!(paths["c"], "A/B/C");
    }

    #[test]
    fn folder_path_cycle_does_not_hang() {
        // Corrupted metadata: a ⇄ b parent cycle. Must terminate.
        let folders = vec![folder("a", Some("b"), "A"), folder("b", Some("a"), "B")];
        let paths = build_folder_paths(&folders);
        assert!(paths.contains_key("a"));
        assert!(paths.contains_key("b"));
    }

    #[test]
    fn colliding_rel_paths_get_stable_suffixes() {
        let mut used = HashSet::new();
        let first = dedup_rel_path("Notes/Todo.pdf".into(), "aaaa-1111", &mut used);
        let second = dedup_rel_path("Notes/Todo.pdf".into(), "bbbb-2222", &mut used);
        assert_eq!(first, "Notes/Todo.pdf");
        assert_eq!(second, "Notes/Todo-bbbb2222.pdf");
        // Case-insensitive: "todo.pdf" collides with "Todo.pdf" on APFS.
        let third = dedup_rel_path("Notes/todo.pdf".into(), "cccc-3333", &mut used);
        assert_eq!(third, "Notes/todo-cccc3333.pdf");
    }
}
