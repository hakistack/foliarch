//! Office Open XML import.

mod docx;
mod package;
mod xlsx;

pub use docx::import_docx;
pub use package::declared_type;
pub use xlsx::import_xlsx;
