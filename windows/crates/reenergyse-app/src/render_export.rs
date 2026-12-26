//! The single document→bytes export pipeline, plus the shared filename
//! sanitizer.
//!
//! Before this module existed the "render a document to a PDF/EPUB byte
//! buffer" logic lived in four near-copies (`open_document`,
//! `prepare_export_pdf`, the bulk exporter's `render_document_bytes`, and
//! two thumbnail-fallback twins), and three different filename sanitizers
//! had already diverged: drag-out names, bulk-export names, and transcript
//! names were each cleaned by different rules. Every caller now goes
//! through [`render_export_bytes`] and [`sanitize`].
//!
//! The pipeline, for one document manifest:
//!
//! * **PDF body** — the stored blob, with the `.rm` annotation layers
//!   stroked on top when `include_annotations` (plan built from the
//!   document's `.content`; on any overlay failure the bare body is used
//!   so an export never breaks outright).
//! * **EPUB body** — copied verbatim (nothing to composite onto).
//! * **Notebook** (no body file) — `.rm` ink rendered to a fresh PDF,
//!   falling back to stitched thumbnail PNGs when the ink can't be parsed
//!   (pre-v6 notebooks). The fallback is reported via
//!   [`RenderedExport::legacy_fallback`] so interactive callers can warn
//!   the user *why* the output is fuzzy.

use reenergyse_core::{Library, Manifest};

/// Result of [`render_export_bytes`]. (Callers already know the output
/// extension — they derive it from the manifest up front to build cache
/// keys without rendering.)
pub(crate) struct RenderedExport {
    pub bytes: Vec<u8>,
    /// True when the notebook had `.rm` ink that could not be rendered and
    /// the output fell back to low-resolution thumbnails. Interactive
    /// callers surface the legacy-format warning; batch callers just log.
    pub legacy_fallback: bool,
}

/// Render one document to exportable bytes. CPU-bound for notebooks and
/// annotated PDFs — call from a worker thread (`spawn_blocking`), not
/// directly on the async runtime.
pub(crate) fn render_export_bytes(
    doc_id: &str,
    visible_name: &str,
    manifest: &Manifest,
    include_annotations: bool,
    lib: &Library,
) -> Result<RenderedExport, String> {
    let err = |e: reenergyse_core::CoreError| e.to_string();

    if let Some(body) = manifest
        .files
        .iter()
        .find(|f| f.path.ends_with(".pdf") || f.path.ends_with(".epub"))
    {
        // Defensive extension allow-list (audit fix H8): a crafted manifest
        // must not be able to choose an arbitrary output extension.
        let ext = if body.path.ends_with(".pdf") { "pdf" } else { "epub" };
        let mut bytes = lib.read_blob(&body.sha256).map_err(err)?;
        if ext == "pdf" && include_annotations {
            // On any failure fall back to the bare body rather than failing
            // the export: a wrong-but-openable PDF beats no PDF, and the
            // warn!-level log keeps the cause discoverable.
            match pdf_annotation_plan(manifest, doc_id, lib) {
                Ok(plan) if !plan.is_empty() => {
                    match reenergyse_render::assemble_annotated_pdf(&bytes, &plan) {
                        Ok(assembled) => bytes = assembled,
                        Err(e) => tracing::warn!("export overlay failed for {doc_id}: {e}"),
                    }
                }
                Ok(_) => {}
                Err(e) => {
                    tracing::warn!("export annotation plan failed for {doc_id}: {e}")
                }
            }
        }
        return Ok(RenderedExport {
            bytes,
            legacy_fallback: false,
        });
    }

    // Notebook: render the `.rm` ink files, in page order.
    let mut rm_pages: Vec<_> = manifest
        .files
        .iter()
        .filter(|f| f.path.ends_with(".rm") && !f.path.contains(".thumbnails"))
        .collect();
    rm_pages.sort_by(|a, b| a.path.cmp(&b.path));

    if !rm_pages.is_empty() {
        let mut bufs = Vec::with_capacity(rm_pages.len());
        for f in &rm_pages {
            bufs.push(lib.read_blob(&f.sha256).map_err(err)?);
        }
        match reenergyse_render::build_pdf_from_rm_files(visible_name, &bufs) {
            Ok(bytes) => {
                return Ok(RenderedExport {
                    bytes,
                    legacy_fallback: false,
                })
            }
            Err(e) => {
                tracing::warn!(
                    "ink rendering failed for {doc_id}: {e}; falling back to thumbnails"
                );
                let bytes = thumbnail_fallback_pdf(lib, manifest, visible_name)?;
                return Ok(RenderedExport {
                    bytes,
                    legacy_fallback: true,
                });
            }
        }
    }

    // No ink at all — thumbnails are the only source. Not flagged as a
    // legacy fallback: there was never anything sharper to render.
    let bytes = thumbnail_fallback_pdf(lib, manifest, visible_name)?;
    Ok(RenderedExport {
        bytes,
        legacy_fallback: false,
    })
}

fn thumbnail_fallback_pdf(
    lib: &Library,
    manifest: &Manifest,
    title: &str,
) -> Result<Vec<u8>, String> {
    let mut thumbs: Vec<_> = manifest
        .files
        .iter()
        .filter(|f| f.path.ends_with(".png") && f.path.contains(".thumbnails"))
        .collect();
    if thumbs.is_empty() {
        return Err(
            "notebook has no .rm ink files we can parse and no thumbnails to fall back on \
             — sync the device once (or open and edit the notebook on the tablet first) \
             and try again"
                .to_string(),
        );
    }
    thumbs.sort_by(|a, b| a.path.cmp(&b.path));
    let mut pages = Vec::with_capacity(thumbs.len());
    for f in &thumbs {
        pages.push(lib.read_blob(&f.sha256).map_err(|e| e.to_string())?);
    }
    reenergyse_render::build_pdf_from_pngs(title, &pages)
}

/// Build the page assembly plan for `reenergyse_render::assemble_annotated_pdf`.
///
/// Reads the document's `.content` blob to get the page ordering — including
/// notebook pages the user inserted *between* PDF pages — and pairs each with
/// its `.rm` ink layer (if any). Returns an empty vec when the document has no
/// `.content` page list (the caller then leaves the PDF untouched).
pub(crate) fn pdf_annotation_plan(
    manifest: &Manifest,
    doc_id: &str,
    lib: &Library,
) -> Result<Vec<reenergyse_render::PageSpec>, String> {
    let content_path = format!("{doc_id}.content");
    let Some(cf) = manifest.files.iter().find(|f| f.path == content_path) else {
        return Ok(vec![]);
    };

    let content_bytes = lib.read_blob(&cf.sha256).map_err(|e| e.to_string())?;
    let content_json: serde_json::Value = match serde_json::from_slice(&content_bytes) {
        Ok(v) => v,
        Err(_) => return Ok(vec![]),
    };

    // Map page UUID -> sha256 for all .rm files belonging to this document.
    let rm_prefix = format!("{doc_id}/");
    let rm_map: std::collections::HashMap<&str, _> = manifest
        .files
        .iter()
        .filter(|f| f.path.starts_with(&rm_prefix) && f.path.ends_with(".rm"))
        .filter_map(|f| {
            let rest = f.path.strip_prefix(&rm_prefix)?;
            let uuid = rest.strip_suffix(".rm")?;
            Some((uuid, &f.sha256))
        })
        .collect();

    let mut plan = Vec::new();
    for (source_index, page_uuid) in content_page_targets(&content_json) {
        let rm = match rm_map.get(page_uuid.as_str()) {
            Some(&sha) => Some(lib.read_blob(sha).map_err(|e| e.to_string())?),
            None => None,
        };
        // An inserted page with no ink has nothing to render and no backing
        // page to keep — skip it rather than emit an empty page.
        if source_index.is_none() && rm.is_none() {
            continue;
        }
        plan.push(reenergyse_render::PageSpec { source_index, rm });
    }
    Ok(plan)
}

/// Extract `(source_page_index, page_uuid)` entries from a parsed `.content`,
/// handling both reMarkable content-file layouts. `source_page_index` is
/// `Some(i)` for a page backed by PDF page `i`, or `None` for a notebook page
/// the user inserted between PDF pages (which has no backing PDF page).
///
/// * **formatVersion 2** (current devices, incl. reMarkable Paper Pro):
///   pages live under `cPages.pages[]` as *objects*, each with an `id` (the
///   page UUID) and, for PDF-backed pages, a `redir.value` (0-based backing
///   PDF page index). A missing `redir` marks an inserted notebook page.
/// * **formatVersion 1** (legacy): a top-level `pages[]` array of UUID
///   *strings*, positionally aligned with the PDF pages.
///
/// The old code understood neither the fV2 shape (so fV2 PDFs reported "no
/// annotations" and exported the bare source) nor inserted pages (which it
/// mapped onto the array index, stamping their ink on top of real PDF pages).
fn content_page_targets(content_json: &serde_json::Value) -> Vec<(Option<usize>, String)> {
    if let Some(arr) = content_json
        .pointer("/cPages/pages")
        .and_then(|v| v.as_array())
    {
        return arr
            .iter()
            .filter_map(|page| {
                let id = page.get("id")?.as_str()?.to_string();
                let redir = page
                    .get("redir")
                    .and_then(|r| r.get("value"))
                    .and_then(serde_json::Value::as_u64)
                    .map(|v| v as usize);
                Some((redir, id))
            })
            .collect();
    }

    if let Some(arr) = content_json.get("pages").and_then(|v| v.as_array()) {
        return arr
            .iter()
            .enumerate()
            .filter_map(|(i, v)| Some((Some(i), v.as_str()?.to_string())))
            .collect();
    }

    vec![]
}

/// Turn a document/folder title into a safe cross-platform file or
/// directory name. Human-friendly: spaces, unicode, and punctuation are
/// kept; only path separators and Windows-illegal characters are replaced
/// with `-`, control characters are dropped, leading/trailing dots and
/// spaces are trimmed (Windows silently drops trailing dots/spaces on
/// write), and Windows reserved device names are prefix-rescued.
pub(crate) fn sanitize(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        if matches!(c, '/' | '\\' | ':' | '<' | '>' | '"' | '|' | '?' | '*') {
            out.push('-');
        } else if !c.is_control() {
            out.push(c);
        }
    }
    let trimmed = out.trim_matches(|c: char| c == '.' || c == ' ');
    if trimmed.is_empty() {
        return "Untitled".into();
    }
    // Reserved-name check looks at the bare stem (everything before
    // the first `.`) case-insensitively — Windows reserves these
    // regardless of extension or casing.
    let stem = trimmed.split('.').next().unwrap_or(trimmed);
    let reserved = matches!(
        stem.to_ascii_uppercase().as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM0"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT0"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    );
    if reserved {
        // Prefix-rescue a reserved name so the on-disk filename is
        // legal on Windows but still recognisable to the user. A
        // doc the user titled "CON" exports as "doc-CON".
        format!("doc-{trimmed}")
    } else {
        trimmed.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::{content_page_targets, sanitize};

    #[test]
    fn sanitize_keeps_human_friendly_names() {
        assert_eq!(sanitize("Hello World"), "Hello World");
        assert_eq!(sanitize("Meeting notes (2026)"), "Meeting notes (2026)");
        assert_eq!(sanitize("a/b\\c?d*e:f"), "a-b-c-d-e-f");
    }

    #[test]
    fn sanitize_empty_after_strip_falls_back_to_untitled() {
        assert_eq!(sanitize(""), "Untitled");
        assert_eq!(sanitize(".."), "Untitled");
        assert_eq!(sanitize("   "), "Untitled");
        assert_eq!(sanitize("..."), "Untitled");
    }

    #[test]
    fn sanitize_trailing_dot_or_space_is_dropped() {
        // Windows would otherwise silently truncate to "foo".
        assert_eq!(sanitize("foo."), "foo");
        assert_eq!(sanitize("foo "), "foo");
        assert_eq!(sanitize(".foo."), "foo");
    }

    #[test]
    fn sanitize_windows_reserved_names_are_prefixed() {
        assert_eq!(sanitize("CON"), "doc-CON");
        assert_eq!(sanitize("nul"), "doc-nul");
        assert_eq!(sanitize("LPT1"), "doc-LPT1");
        // Non-reserved names with the same prefix are untouched.
        assert_eq!(sanitize("Console"), "Console");
        assert_eq!(sanitize("Connor"), "Connor");
    }

    #[test]
    fn parses_format_version_2_cpages() {
        // Shape taken verbatim from a real reMarkable Paper Pro PDF
        // `.content` (formatVersion 2): pages are objects under
        // `cPages.pages`, with the backing PDF page in `redir.value`.
        let json = serde_json::json!({
            "formatVersion": 2,
            "cPages": {
                "pages": [
                    { "id": "f02d67cd-4558-4d90-8b54-bfdc7ebe43cd",
                      "redir": { "timestamp": "2:2", "value": 0 } },
                    { "id": "2b91c8e2-6a8d-4c55-98c5-b332c9731e88",
                      "redir": { "timestamp": "2:2", "value": 1 } }
                ]
            }
        });
        assert_eq!(
            content_page_targets(&json),
            vec![
                (Some(0), "f02d67cd-4558-4d90-8b54-bfdc7ebe43cd".to_string()),
                (Some(1), "2b91c8e2-6a8d-4c55-98c5-b332c9731e88".to_string()),
            ]
        );
    }

    #[test]
    fn inserted_pages_have_no_source_index() {
        // Real "04_June2026 Roadmap" shape: two inserted note pages (no
        // `redir`) between PDF pages 0 and 1 → 18 notebook pages over a
        // 16-page PDF. Inserted pages must report `None`, not the array index.
        let json = serde_json::json!({
            "cPages": {
                "pages": [
                    { "id": "p0", "redir": { "value": 0 } },
                    { "id": "ins1" },
                    { "id": "ins2" },
                    { "id": "p1", "redir": { "value": 1 } },
                    { "id": "p2", "redir": { "value": 2 } }
                ]
            }
        });
        assert_eq!(
            content_page_targets(&json),
            vec![
                (Some(0), "p0".to_string()),
                (None, "ins1".to_string()),
                (None, "ins2".to_string()),
                (Some(1), "p1".to_string()),
                (Some(2), "p2".to_string()),
            ]
        );
    }

    #[test]
    fn parses_legacy_top_level_pages() {
        let json = serde_json::json!({ "pages": ["aaa", "bbb", "ccc"] });
        assert_eq!(
            content_page_targets(&json),
            vec![
                (Some(0), "aaa".to_string()),
                (Some(1), "bbb".to_string()),
                (Some(2), "ccc".to_string())
            ]
        );
    }

    #[test]
    fn empty_when_no_pages() {
        assert!(content_page_targets(&serde_json::json!({})).is_empty());
    }
}
