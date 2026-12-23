//! Office Open XML import.

mod docx;
mod package;

pub use docx::import_docx;
pub use package::declared_type;
