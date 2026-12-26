//! Office Open XML import.

mod docx;
mod package;
mod pptx;
mod xlsx;

pub use docx::{equation, import_docx};
pub use package::declared_type;
pub use pptx::import_pptx;
pub use xlsx::import_xlsx;
