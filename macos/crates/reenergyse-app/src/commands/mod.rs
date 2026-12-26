//! Tauri command handlers, split by domain.
//!
//! The public surface is the union of `pub use` glob re-exports below,
//! so `lib.rs` continues to reference each command by its short name
//! (`commands::open_library`) without caring which sub-file it lives in.
//! The glob form is required because `#[tauri::command]` generates
//! `__cmd__<name>` helpers per command that `tauri::generate_handler!`
//! needs at the re-exported path; a selective `pub use` only brings the
//! function and loses the macro shim.
//!
//! Helpers shared across command modules (the render-to-bytes export
//! pipeline, the filename sanitizer) live in `crate::render_export`.

mod device;
mod documents;
mod export;
mod folders;
mod import;
mod library;
mod logs;
mod misc;
mod sync;

pub use device::*;
pub use documents::*;
pub use export::*;
pub use folders::*;
pub use import::*;
pub use library::*;
pub use logs::*;
pub use misc::*;
pub use sync::*;
