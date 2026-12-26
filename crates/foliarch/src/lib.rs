//! Foliarch converts documents without an office suite.
//!
//! ```no_run
//! use foliarch::{ConvertOptions, Engine, Format};
//!
//! let engine = Engine::builder().build();
//! let options = ConvertOptions::new(Format::Pdf);
//! let report = engine.convert_file("report.docx", "report.pdf", &options)?;
//! for problem in &report.diagnostics {
//!     eprintln!("{}: {}", problem.code, problem.message);
//! }
//! # Ok::<(), foliarch::Error>(())
//! ```
//!
//! [`Format::conversions`] lists what the engine can do. Every difference
//! from the source that the engine knows of is in [`Report::diagnostics`].
//!
//! The module [`document`] describes new documents in code, such as invoices and
//! reports, and [`Engine::write_document`] makes PDF files of them.

mod engine;
mod format;

pub use engine::{ConvertOptions, Engine, EngineBuilder, Inspection, Report, write_atomically};
pub use foliarch_core::calendar::Moment;
pub use foliarch_core::{
    Diagnostic, DiagnosticKind, Diagnostics, Error, Limits, Result, Twips, scan, sheet, word,
};
pub use foliarch_embed::Embedder;
pub use foliarch_layout as layout;
pub use foliarch_pdf::document;
pub use foliarch_search as search;
pub use format::{Conversion, Fidelity, Format};
