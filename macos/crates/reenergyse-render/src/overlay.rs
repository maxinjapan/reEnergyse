//! Compose `.rm` v6 annotations with an existing PDF. Uses `lopdf` directly
//! because `printpdf` can't modify an existing document. Two cases:
//!
//! * **Annotated source page** — the `.rm` layer is stroked on top of the
//!   matching PDF page (a content stream is appended and the page box grown
//!   in both axes to fit ink drawn past the edges).
//! * **Inserted note page** — a notebook page the user added *between* PDF
//!   pages (reMarkable `.content` `redir == null`). It has no backing PDF
//!   page, so a fresh page is created and spliced into the page order.
//!
//! Both share two ExtGState resources (opaque ink + highlighter alpha).
//!
//! ## Coordinate system
//!
//! `.rm` v6 ink is stored in device pixels at the panel DPI, x centred on
//! the page's vertical midline, y growing downward from the page top. A
//! single uniform factor ([`OVERLAY_PT_PER_DEVICE`], `72/226`) maps it to
//! PDF points. This holds for every v6 file regardless of the `.content`
//! formatVersion — an earlier `AnnotationScale::ScreenCanvas` branch that
//! scaled "legacy" documents to a bestFit screen rectangle was based on a
//! misdiagnosis (the motivating document was formatVersion 2 all along)
//! and has been removed. Pre-v6 ink (`RemarkableFile::Other`) is not
//! rendered here at all.

use rm_parser::shared::tool::Tool;
use rm_parser::v6::scene_item::line::Line;
use rm_parser::RemarkableFile;

use crate::dims::{OVERLAY_MARGIN_PT, OVERLAY_PT_PER_DEVICE};
use crate::strokes::{
    collect_v6_renderables, is_visible_tool, mean, stroke_color_rgb, width_pt_for,
};

/// One output page in an assembled annotated PDF.
pub struct PageSpec {
    /// `Some(i)` keeps source PDF page `i` (0-based), stroking `rm` on top if
    /// present. `None` inserts a brand-new page rendered from `rm` — a
    /// notebook page the user added between PDF pages.
    pub source_index: Option<usize>,
    /// The `.rm` annotation layer for this page, if any.
    pub rm: Option<Vec<u8>>,
}

/// Build the output PDF from `plan`: the ordered list of pages, each either a
/// kept (optionally annotated) source page or a freshly inserted note page.
///
/// When the plan contains no inserted pages this only appends content streams
/// to the matching pages and leaves the page tree untouched (the low-risk
/// path). When it does, the page tree is flattened and rebuilt in plan order
/// so inserted notes land between the right PDF pages instead of being drawn
/// on top of them.
pub fn assemble_annotated_pdf(pdf_bytes: &[u8], plan: &[PageSpec]) -> Result<Vec<u8>, String> {
    if plan.is_empty() {
        return Ok(pdf_bytes.to_vec());
    }

    let mut doc = lopdf::Document::load_mem(pdf_bytes).map_err(|e| format!("PDF parse: {e}"))?;
    let pages = doc.get_pages();

    // Two named ExtGState objects shared across every annotated page: opaque
    // for normal ink, 0.39 alpha + Multiply blend for highlighter.
    let opaque_gs_id = doc.add_object(annotation_gs_dict(1.0, None));
    let hl_gs_id = doc.add_object(annotation_gs_dict(0.39, Some("Multiply")));

    let has_inserts = plan.iter().any(|s| s.source_index.is_none());

    if !has_inserts {
        // Pure overlay: touch only the pages that carry ink.
        for spec in plan {
            let (Some(idx), Some(rm_bytes)) = (spec.source_index, spec.rm.as_ref()) else {
                continue;
            };
            if let Some(&page_id) = pages.get(&((idx + 1) as u32)) {
                overlay_on_page(&mut doc, page_id, rm_bytes, opaque_gs_id, hl_gs_id)?;
            }
        }
        return save(doc);
    }

    // Inserted pages need the page tree rebuilt. Every kept page here is
    // self-contained (reMarkable PDFs carry MediaBox + Resources + Contents
    // on each page), so flattening to a single Pages node is safe.
    let pages_root = pages_root_id(&doc)?;
    let mut kids: Vec<lopdf::Object> = Vec::with_capacity(plan.len());
    let mut used: std::collections::HashSet<usize> = std::collections::HashSet::new();

    for spec in plan {
        match spec.source_index {
            Some(idx) => {
                let Some(&page_id) = pages.get(&((idx + 1) as u32)) else {
                    continue;
                };
                if let Some(rm_bytes) = spec.rm.as_ref() {
                    overlay_on_page(&mut doc, page_id, rm_bytes, opaque_gs_id, hl_gs_id)?;
                }
                reparent(&mut doc, page_id, pages_root);
                kids.push(lopdf::Object::Reference(page_id));
                used.insert(idx);
            }
            None => {
                if let Some(rm_bytes) = spec.rm.as_ref() {
                    if let Some(page_id) =
                        make_inserted_page(&mut doc, rm_bytes, pages_root, opaque_gs_id, hl_gs_id)
                    {
                        kids.push(lopdf::Object::Reference(page_id));
                    }
                }
            }
        }
    }

    // Safety net: never silently drop a source page the plan failed to
    // mention (e.g. a `.content` that lists fewer pages than the PDF has).
    for (&num, &page_id) in &pages {
        let idx = (num - 1) as usize;
        if !used.contains(&idx) {
            reparent(&mut doc, page_id, pages_root);
            kids.push(lopdf::Object::Reference(page_id));
        }
    }

    let count = kids.len() as i64;
    if let Ok(root) = doc.get_dictionary_mut(pages_root) {
        root.set("Kids", lopdf::Object::Array(kids));
        root.set("Count", count);
    }

    save(doc)
}

fn save(mut doc: lopdf::Document) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    doc.save_to(&mut out).map_err(|e| format!("PDF save: {e}"))?;
    Ok(out)
}

/// The document's root `Pages` tree node (`/Root /Pages`).
fn pages_root_id(doc: &lopdf::Document) -> Result<lopdf::ObjectId, String> {
    let root = doc
        .trailer
        .get(b"Root")
        .and_then(lopdf::Object::as_reference)
        .map_err(|e| format!("PDF /Root: {e}"))?;
    doc.get_dictionary(root)
        .and_then(|d| d.get(b"Pages"))
        .and_then(lopdf::Object::as_reference)
        .map_err(|e| format!("PDF /Pages: {e}"))
}

fn reparent(doc: &mut lopdf::Document, page_id: lopdf::ObjectId, parent: lopdf::ObjectId) {
    if let Ok(d) = doc.get_dictionary_mut(page_id) {
        d.set("Parent", lopdf::Object::Reference(parent));
    }
}

/// The renderable stroke lines of a parsed `.rm` file. Empty for pre-v6
/// files (whose ink this overlay does not render).
fn renderable_lines(rm: &RemarkableFile) -> Vec<&Line> {
    match rm {
        RemarkableFile::V6 { blocks, .. } => collect_v6_renderables(blocks).0,
        RemarkableFile::Other { .. } => Vec::new(),
    }
}

/// Stroke one `.rm` layer onto an existing PDF page: parse the layer, then
/// hand its lines to [`overlay_lines_on_page`]. Unparseable or empty layers
/// leave the page untouched.
fn overlay_on_page(
    doc: &mut lopdf::Document,
    page_id: lopdf::ObjectId,
    rm_bytes: &[u8],
    opaque_gs_id: lopdf::ObjectId,
    hl_gs_id: lopdf::ObjectId,
) -> Result<(), String> {
    let Ok(rm) = RemarkableFile::read(rm_bytes) else {
        return Ok(());
    };
    let lines = renderable_lines(&rm);
    overlay_lines_on_page(doc, page_id, &lines, opaque_gs_id, hl_gs_id)
}

/// Append the ink content stream for `lines` to a page, register the shared
/// ExtGStates, and grow the page box in both axes to fit ink drawn past the
/// page edges (margin notes).
fn overlay_lines_on_page(
    doc: &mut lopdf::Document,
    page_id: lopdf::ObjectId,
    lines: &[&Line],
    opaque_gs_id: lopdf::ObjectId,
    hl_gs_id: lopdf::ObjectId,
) -> Result<(), String> {
    let media_box = annotation_media_box(doc, page_id);
    let Some(rendered) = annotation_content_stream(lines, &media_box) else {
        return Ok(());
    };

    doc.add_graphics_state(page_id, "RhGsOp", opaque_gs_id)
        .map_err(|e| format!("page ExtGState: {e}"))?;
    doc.add_graphics_state(page_id, "RhGsHl", hl_gs_id)
        .map_err(|e| format!("page ExtGState: {e}"))?;
    doc.add_page_contents(page_id, rendered.stream)
        .map_err(|e| format!("page contents: {e}"))?;
    set_page_media_box(doc, page_id, &media_box.grown_to(&rendered.ink_box));
    Ok(())
}

/// Create a standalone PDF page rendered from a `.rm` notebook page (no
/// backing PDF page). Sized to the ink it contains plus a margin. Returns the
/// new page's object id, or `None` if the layer has nothing to draw.
fn make_inserted_page(
    doc: &mut lopdf::Document,
    rm_bytes: &[u8],
    parent: lopdf::ObjectId,
    opaque_gs_id: lopdf::ObjectId,
    hl_gs_id: lopdf::ObjectId,
) -> Option<lopdf::ObjectId> {
    let rm = RemarkableFile::read(rm_bytes).ok()?;
    let lines = renderable_lines(&rm);
    let (stream, media) = inserted_page_content(&lines)?;

    let content_id = doc.add_object(lopdf::Stream::new(lopdf::Dictionary::new(), stream));

    let mut ext_gstate = lopdf::Dictionary::new();
    ext_gstate.set("RhGsOp", lopdf::Object::Reference(opaque_gs_id));
    ext_gstate.set("RhGsHl", lopdf::Object::Reference(hl_gs_id));
    let mut resources = lopdf::Dictionary::new();
    resources.set("ExtGState", lopdf::Object::Dictionary(ext_gstate));

    let mut page = lopdf::Dictionary::new();
    page.set("Type", lopdf::Object::Name(b"Page".to_vec()));
    page.set("Parent", lopdf::Object::Reference(parent));
    page.set("MediaBox", media.to_object());
    page.set("Resources", lopdf::Object::Dictionary(resources));
    page.set("Contents", lopdf::Object::Reference(content_id));
    Some(doc.add_object(lopdf::Object::Dictionary(page)))
}

fn annotation_gs_dict(alpha: f32, blend_mode: Option<&str>) -> lopdf::Object {
    let mut d = lopdf::Dictionary::new();
    d.set("Type", lopdf::Object::Name(b"ExtGState".to_vec()));
    d.set("CA", lopdf::Object::Real(alpha));
    d.set("ca", lopdf::Object::Real(alpha));
    if let Some(bm) = blend_mode {
        d.set("BM", lopdf::Object::Name(bm.as_bytes().to_vec()));
    }
    lopdf::Object::Dictionary(d)
}

/// A page's rectangle in PDF user space: `[x0, y0]` lower-left,
/// `[x1, y1]` upper-right (PDF y points up).
#[derive(Clone, Copy, Debug, PartialEq)]
struct MediaBox {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
}

impl MediaBox {
    fn width(&self) -> f32 {
        self.x1 - self.x0
    }

    /// Return a box grown in *both* axes so it also contains `ink` (plus a
    /// small margin). Ink inside the page leaves the box unchanged; ink past
    /// any edge — margin notes — expands that edge. The official reMarkable
    /// export grows the page the same way; the previous behaviour (width
    /// fixed, vertical growth only) clipped ink drawn in the side margins.
    fn grown_to(&self, ink: &InkBox) -> MediaBox {
        MediaBox {
            x0: self.x0.min(ink.min_x - OVERLAY_MARGIN_PT),
            x1: self.x1.max(ink.max_x + OVERLAY_MARGIN_PT),
            y0: self.y0.min(ink.min_y - OVERLAY_MARGIN_PT),
            y1: self.y1.max(ink.max_y + OVERLAY_MARGIN_PT),
        }
    }

    /// A box tightly enclosing `ink` plus a margin on every side. Used for
    /// inserted note pages, which have no backing page to anchor to — the
    /// page simply becomes the size of what was written.
    fn around_ink(ink: &InkBox) -> MediaBox {
        MediaBox {
            x0: ink.min_x - OVERLAY_MARGIN_PT,
            y0: ink.min_y - OVERLAY_MARGIN_PT,
            x1: ink.max_x + OVERLAY_MARGIN_PT,
            y1: ink.max_y + OVERLAY_MARGIN_PT,
        }
    }

    fn to_object(self) -> lopdf::Object {
        lopdf::Object::Array(vec![
            lopdf::Object::Real(self.x0),
            lopdf::Object::Real(self.y0),
            lopdf::Object::Real(self.x1),
            lopdf::Object::Real(self.y1),
        ])
    }
}

/// Extent (PDF points) actually covered by drawn ink, including half the
/// stroke width so fat strokes at the edge aren't shaved.
struct InkBox {
    min_x: f32,
    max_x: f32,
    min_y: f32,
    max_y: f32,
}

struct Rendered {
    stream: Vec<u8>,
    ink_box: InkBox,
}

fn annotation_media_box(doc: &lopdf::Document, page_id: lopdf::ObjectId) -> MediaBox {
    let parse_box = |dict: &lopdf::Dictionary| -> Option<MediaBox> {
        let arr = dict.get(b"MediaBox").ok()?.as_array().ok()?;
        if arr.len() < 4 {
            return None;
        }
        let f = |o: &lopdf::Object| -> f32 {
            match o {
                lopdf::Object::Integer(i) => *i as f32,
                lopdf::Object::Real(r) => *r,
                _ => 0.0,
            }
        };
        // Normalise so x0<x1, y0<y1 regardless of how the array was written.
        let (x0, x1) = (f(&arr[0]).min(f(&arr[2])), f(&arr[0]).max(f(&arr[2])));
        let (y0, y1) = (f(&arr[1]).min(f(&arr[3])), f(&arr[1]).max(f(&arr[3])));
        if x1 > x0 && y1 > y0 {
            Some(MediaBox { x0, y0, x1, y1 })
        } else {
            None
        }
    };

    if let Ok(d) = doc.get_dictionary(page_id) {
        if let Some(b) = parse_box(d) {
            return b;
        }
        // MediaBox may be inherited from the parent Pages node.
        if let Ok(parent_id) = d.get(b"Parent").and_then(lopdf::Object::as_reference) {
            if let Ok(parent) = doc.get_dictionary(parent_id) {
                if let Some(b) = parse_box(parent) {
                    return b;
                }
            }
        }
    }
    MediaBox { x0: 0.0, y0: 0.0, x1: 595.0, y1: 842.0 } // A4 fallback
}

/// Write the expanded `MediaBox` directly onto the page object, overriding
/// any inherited value so the growth actually takes effect.
fn set_page_media_box(doc: &mut lopdf::Document, page_id: lopdf::ObjectId, b: &MediaBox) {
    if let Ok(dict) = doc.get_dictionary_mut(page_id) {
        dict.set(
            "MediaBox",
            lopdf::Object::Array(vec![
                lopdf::Object::Real(b.x0),
                lopdf::Object::Real(b.y0),
                lopdf::Object::Real(b.x1),
                lopdf::Object::Real(b.y1),
            ]),
        );
    }
}

/// Render stroke lines for *overlay* onto an existing page: a uniform
/// device→point scale, x centred on the page's vertical midline, y flipped
/// and anchored to the page top.
fn annotation_content_stream(lines: &[&Line], media: &MediaBox) -> Option<Rendered> {
    let s = OVERLAY_PT_PER_DEVICE;
    let page_cx = media.x0 + media.width() / 2.0;
    let page_top = media.y1;
    render_strokes(lines, |x, y| (page_cx + x * s, page_top - y * s))
}

/// Render stroke lines as a standalone page: x/y are scaled and y-flipped
/// about the origin (no page to anchor to). Returns the ink content stream
/// and a page box sized to enclose it.
fn inserted_page_content(lines: &[&Line]) -> Option<(Vec<u8>, MediaBox)> {
    let scale = OVERLAY_PT_PER_DEVICE;
    let rendered = render_strokes(lines, |x, y| (x * scale, -y * scale))?;
    Some((rendered.stream, MediaBox::around_ink(&rendered.ink_box)))
}

/// Emit a PDF content stream stroking every visible line, mapping each
/// device-space point through `map_xy`. Highlighters are drawn first (under
/// the ink) with butt caps; pens use round caps. Returns the stream and the
/// covered ink extent (incl. half stroke width).
fn render_strokes(
    lines: &[&Line],
    map_xy: impl Fn(f32, f32) -> (f32, f32),
) -> Option<Rendered> {
    use std::fmt::Write;

    if lines.is_empty() {
        return None;
    }

    let mut min_x = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_y = f32::NEG_INFINITY;

    let mut s = String::new();
    s.push_str("q\n1 J\n1 j\n/RhGsOp gs\n");

    let mut ordered: Vec<&Line> = lines.to_vec();
    ordered.sort_by_key(|l| if matches!(l.tool(), Tool::Highlighter | Tool::Shader) { 0_u8 } else { 1 });

    let mut last_rgb: Option<(f32, f32, f32)> = None;
    let mut last_w: Option<f32> = None;
    let mut last_is_hl = false;

    for line in &ordered {
        if !is_visible_tool(line.tool()) {
            continue;
        }
        let pts = line.points();
        if pts.is_empty() {
            continue;
        }

        let tool = line.tool();
        let is_hl = matches!(tool, Tool::Highlighter | Tool::Shader);

        if is_hl != last_is_hl {
            s.push_str(if is_hl { "/RhGsHl gs\n0 J\n" } else { "/RhGsOp gs\n1 J\n" });
            last_is_hl = is_hl;
        }

        let rgb = stroke_color_rgb(tool, line.color());
        if last_rgb != Some(rgb) {
            let _ = writeln!(s, "{:.4} {:.4} {:.4} RG", rgb.0, rgb.1, rgb.2);
            last_rgb = Some(rgb);
        }

        let thickness = (line.thickness_scale() as f32).clamp(0.3, 3.0);
        let widths: Vec<f32> = pts.iter().map(|p| width_pt_for(tool, p, thickness)).collect();
        let mapped: Vec<(f32, f32)> = pts.iter().map(|p| map_xy(p.x(), p.y())).collect();

        for (&(x, y), w) in mapped.iter().zip(&widths) {
            min_x = min_x.min(x - w / 2.0);
            max_x = max_x.max(x + w / 2.0);
            min_y = min_y.min(y - w / 2.0);
            max_y = max_y.max(y + w / 2.0);
        }

        let chunk_size = match tool {
            Tool::FineLiner | Tool::Marker | Tool::Highlighter | Tool::Shader => usize::MAX,
            _ => 5,
        };
        annot_chunks(&mut s, &mapped, &widths, chunk_size, &mut last_w);
    }

    s.push_str("Q\n");

    if !min_x.is_finite() {
        return None;
    }
    Some(Rendered {
        stream: s.into_bytes(),
        ink_box: InkBox {
            min_x,
            max_x,
            min_y,
            max_y,
        },
    })
}

fn annot_chunks(
    s: &mut String,
    pts: &[(f32, f32)],
    widths: &[f32],
    chunk_size: usize,
    last_w: &mut Option<f32>,
) {
    let n = pts.len();
    if n == 0 {
        return;
    }
    if chunk_size >= n || n < 2 {
        annot_segment(s, pts, mean(widths), last_w);
        return;
    }
    let mut start = 0;
    while start < n - 1 {
        let end = (start + chunk_size).min(n - 1);
        annot_segment(s, &pts[start..=end], mean(&widths[start..=end]), last_w);
        start = end;
    }
}

fn annot_segment(s: &mut String, pts: &[(f32, f32)], width_pt: f32, last_w: &mut Option<f32>) {
    use std::fmt::Write;
    if pts.is_empty() {
        return;
    }
    let w = width_pt.max(0.04);
    if last_w.is_none_or(|lw| (lw - w).abs() > 0.005) {
        let _ = writeln!(s, "{:.3} w", w);
        *last_w = Some(w);
    }
    let (x0, y0) = pts[0];
    if pts.len() == 1 {
        // Duplicate the point so the round cap renders a dot.
        let _ = write!(s, "{:.3} {:.3} m\n{:.3} {:.3} l\nS\n", x0, y0, x0, y0);
    } else {
        let _ = writeln!(s, "{:.3} {:.3} m", x0, y0);
        for (x, y) in &pts[1..] {
            let _ = writeln!(s, "{:.3} {:.3} l", x, y);
        }
        s.push_str("S\n");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rm_parser::shared::pen_color::PenColor;
    use rm_parser::v6::scene_item::point::Point as RmPoint;

    /// A FineLiner line through the given device-space points, with flat
    /// mid-range pressure/width so the rendered stroke width is stable.
    fn fineliner(points: &[(f32, f32)]) -> Line {
        Line::from_parts(
            Tool::FineLiner,
            PenColor::Black,
            1.0,
            0.0,
            points
                .iter()
                .map(|&(x, y)| RmPoint::from_parts(x, y, 0.0, 0.0, 300.0, 128.0))
                .collect(),
        )
    }

    /// Minimal one-page PDF built with lopdf: returns (doc, page_id) with
    /// the given MediaBox.
    fn one_page_doc(w: f32, h: f32) -> (lopdf::Document, lopdf::ObjectId) {
        let mut doc = lopdf::Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let mut page = lopdf::Dictionary::new();
        page.set("Type", lopdf::Object::Name(b"Page".to_vec()));
        page.set("Parent", lopdf::Object::Reference(pages_id));
        page.set(
            "MediaBox",
            lopdf::Object::Array(vec![
                lopdf::Object::Real(0.0),
                lopdf::Object::Real(0.0),
                lopdf::Object::Real(w),
                lopdf::Object::Real(h),
            ]),
        );
        let page_id = doc.add_object(lopdf::Object::Dictionary(page));
        let mut pages = lopdf::Dictionary::new();
        pages.set("Type", lopdf::Object::Name(b"Pages".to_vec()));
        pages.set(
            "Kids",
            lopdf::Object::Array(vec![lopdf::Object::Reference(page_id)]),
        );
        pages.set("Count", 1);
        doc.objects
            .insert(pages_id, lopdf::Object::Dictionary(pages));
        let mut catalog = lopdf::Dictionary::new();
        catalog.set("Type", lopdf::Object::Name(b"Catalog".to_vec()));
        catalog.set("Pages", lopdf::Object::Reference(pages_id));
        let catalog_id = doc.add_object(lopdf::Object::Dictionary(catalog));
        doc.trailer.set("Root", lopdf::Object::Reference(catalog_id));
        (doc, page_id)
    }

    fn page_media_box(doc: &lopdf::Document, page_id: lopdf::ObjectId) -> MediaBox {
        annotation_media_box(doc, page_id)
    }

    #[test]
    fn grown_to_leaves_contained_ink_alone() {
        let media = MediaBox { x0: 0.0, y0: 0.0, x1: 396.0, y1: 612.0 };
        // Ink comfortably inside the page (further than the margin from
        // every edge) must not change the box.
        let ink = InkBox { min_x: 50.0, max_x: 300.0, min_y: 50.0, max_y: 500.0 };
        assert_eq!(media.grown_to(&ink), media);
    }

    #[test]
    fn grown_to_expands_both_axes_past_the_edges() {
        // The corner-clipping bug: ink in the side margins must
        // widen the page, not just grow it vertically.
        let media = MediaBox { x0: 0.0, y0: 0.0, x1: 396.0, y1: 612.0 };
        let ink = InkBox { min_x: -32.0, max_x: 428.0, min_y: -10.0, max_y: 650.0 };
        let grown = media.grown_to(&ink);
        assert_eq!(grown.x0, -32.0 - OVERLAY_MARGIN_PT);
        assert_eq!(grown.x1, 428.0 + OVERLAY_MARGIN_PT);
        assert_eq!(grown.y0, -10.0 - OVERLAY_MARGIN_PT);
        assert_eq!(grown.y1, 650.0 + OVERLAY_MARGIN_PT);
    }

    #[test]
    fn overlay_maps_device_pixels_uniformly() {
        // 226 device px == exactly 72 pt == 1 inch at the panel DPI, on
        // both axes; x is centred on the page midline, y anchored to the
        // page top.
        let media = MediaBox { x0: 0.0, y0: 0.0, x1: 396.0, y1: 612.0 };
        let line = fineliner(&[(0.0, 0.0), (226.0, 226.0)]);
        let rendered = annotation_content_stream(&[&line], &media).expect("ink rendered");
        let ink = rendered.ink_box;
        // Stroke half-width blurs the exact bbox; allow 2 pt of slack.
        let cx = 198.0;
        let top = 612.0;
        assert!((ink.min_x - cx).abs() < 2.0, "min_x {} !~ {cx}", ink.min_x);
        assert!((ink.max_x - (cx + 72.0)).abs() < 2.0, "max_x {} !~ {}", ink.max_x, cx + 72.0);
        assert!((ink.max_y - top).abs() < 2.0, "max_y {} !~ {top}", ink.max_y);
        assert!((ink.min_y - (top - 72.0)).abs() < 2.0, "min_y {} !~ {}", ink.min_y, top - 72.0);
    }

    #[test]
    fn margin_ink_grows_the_page_in_both_axes() {
        // End-to-end through lopdf: a 396x612 page with ink running well
        // into the side margins (a small book page with corner marks —
        // half-width is 621 device px at this size, ink out to ±723).
        let (mut doc, page_id) = one_page_doc(396.0, 612.0);
        let opaque = doc.add_object(annotation_gs_dict(1.0, None));
        let hl = doc.add_object(annotation_gs_dict(0.39, Some("Multiply")));
        let line = fineliner(&[(-723.0, 0.0), (723.0, 1929.0)]);
        overlay_lines_on_page(&mut doc, page_id, &[&line], opaque, hl).expect("overlay");

        let grown = page_media_box(&doc, page_id);
        // Ink x = ±723 px → ±230.3 pt about the page centre (198) →
        // [-32.3, 428.3] pt, then the margin. Both sides must have grown.
        assert!(grown.x0 < -30.0, "left edge did not grow: {}", grown.x0);
        assert!(grown.x1 > 426.0, "right edge did not grow: {}", grown.x1);
        // Ink y bottom = 1929 px → 614.6 pt below the top → past the page
        // bottom (612) → bottom edge must have grown below 0.
        assert!(grown.y0 < 0.0, "bottom edge did not grow: {}", grown.y0);
        // Top ink is at the page top; the top edge must not shrink.
        assert!(grown.y1 >= 612.0, "top edge shrank: {}", grown.y1);
    }

    #[test]
    fn contained_ink_leaves_the_page_box_untouched() {
        let (mut doc, page_id) = one_page_doc(396.0, 612.0);
        let opaque = doc.add_object(annotation_gs_dict(1.0, None));
        let hl = doc.add_object(annotation_gs_dict(0.39, Some("Multiply")));
        // Ink well inside the page: 100..400 device px ≈ 32..127 pt.
        let line = fineliner(&[(-100.0, 100.0), (100.0, 400.0)]);
        overlay_lines_on_page(&mut doc, page_id, &[&line], opaque, hl).expect("overlay");
        let media = page_media_box(&doc, page_id);
        assert_eq!(media, MediaBox { x0: 0.0, y0: 0.0, x1: 396.0, y1: 612.0 });
    }

    #[test]
    fn inserted_page_is_sized_around_its_ink() {
        let line = fineliner(&[(0.0, 0.0), (452.0, 904.0)]); // 144 x 288 pt
        let (_stream, media) = inserted_page_content(&[&line]).expect("ink rendered");
        // Ink box (incl. stroke width) plus the margin on every side.
        assert!((media.x1 - media.x0 - (144.0 + 2.0 * OVERLAY_MARGIN_PT)).abs() < 3.0);
        assert!((media.y1 - media.y0 - (288.0 + 2.0 * OVERLAY_MARGIN_PT)).abs() < 3.0);
    }

    #[test]
    fn highlighter_strokes_are_emitted_before_ink() {
        let media = MediaBox { x0: 0.0, y0: 0.0, x1: 396.0, y1: 612.0 };
        let pen = fineliner(&[(0.0, 0.0), (100.0, 100.0)]);
        let hl = Line::from_parts(
            Tool::Highlighter,
            PenColor::Yellow,
            1.0,
            0.0,
            vec![
                RmPoint::from_parts(0.0, 50.0, 0.0, 0.0, 300.0, 128.0),
                RmPoint::from_parts(100.0, 50.0, 0.0, 0.0, 300.0, 128.0),
            ],
        );
        // Pen listed first; the highlighter must still be drawn first.
        let rendered = annotation_content_stream(&[&pen, &hl], &media).expect("ink");
        let stream = String::from_utf8(rendered.stream).unwrap();
        let hl_pos = stream.find("/RhGsHl gs").expect("highlighter gs");
        let op_pos = stream.rfind("/RhGsOp gs").expect("opaque gs");
        assert!(hl_pos < op_pos, "highlighter must be under the ink");
    }

    #[test]
    fn empty_plan_returns_input_unchanged() {
        let (doc, _) = one_page_doc(100.0, 100.0);
        let mut bytes = Vec::new();
        let mut doc = doc;
        doc.save_to(&mut bytes).unwrap();
        let out = assemble_annotated_pdf(&bytes, &[]).unwrap();
        assert_eq!(out, bytes);
    }
}
