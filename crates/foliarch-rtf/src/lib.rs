//! Reads documents in the Rich Text Format (RTF 1.9.1).
//!
//! Where the specification leaves open what Word does, the reader follows
//! LibreOffice's importer in `sw/source/writerfilter/rtftok` (MPL-2.0).

mod body;
mod field;
mod font;
mod format;
mod lex;
mod list;
mod math;
mod property;
mod section;
mod shape;
mod table;
mod text;

use foliarch_core::word::WordDocument;
use foliarch_core::{DiagnosticKind, Diagnostics, Error, Limits, Result};

use crate::body::Reader;
use crate::lex::Arena;

/// Reads a document. `accept_changes` shows it as if all tracked changes had
/// been accepted.
///
/// # Errors
///
/// Fails if the input is not RTF or exceeds a limit.
pub fn import_rtf(
    input: &[u8],
    limits: &Limits,
    accept_changes: bool,
) -> Result<(WordDocument, Diagnostics)> {
    if input.len() as u64 > limits.max_input_bytes {
        return Err(Error::LimitExceeded {
            limit: "max_input_bytes",
            max: limits.max_input_bytes,
        });
    }
    if !input.starts_with(b"{\\rtf") {
        return Err(Error::invalid("header", "it is not that of RTF"));
    }
    let arena = Arena::new(input);
    Reader::new(input, &arena, limits, accept_changes).document()
}

fn unsupported(found: &mut Diagnostics, code: &'static str, message: impl Into<String>) {
    found.report(DiagnosticKind::Unsupported, code, message);
}

fn approximated(found: &mut Diagnostics, code: &'static str, message: impl Into<String>) {
    found.report(DiagnosticKind::Approximated, code, message);
}
