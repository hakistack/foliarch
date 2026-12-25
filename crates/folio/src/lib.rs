//! Folio converts documents without an office suite.
//!
//! ```no_run
//! use folio::{ConvertOptions, Engine, Format};
//!
//! let engine = Engine::builder().build();
//! let options = ConvertOptions::new(Format::Pdf);
//! let report = engine.convert_file("report.docx", "report.pdf", &options)?;
//! for problem in &report.diagnostics {
//!     eprintln!("{}: {}", problem.code, problem.message);
//! }
//! # Ok::<(), folio::Error>(())
//! ```
//!
//! [`Format::conversions`] lists what the engine can do. Every difference
//! from the source that the engine knows of is in [`Report::diagnostics`].

mod engine;
mod format;

pub use engine::{ConvertOptions, Engine, EngineBuilder, Inspection, Report, write_atomically};
pub use folio_core::calendar::Moment;
pub use folio_core::{
    Diagnostic, DiagnosticKind, Diagnostics, Error, Limits, Result, Twips, scan, sheet, word,
};
pub use folio_embed::Embedder;
pub use folio_layout as layout;
pub use folio_search as search;
pub use format::{Conversion, Fidelity, Format};
