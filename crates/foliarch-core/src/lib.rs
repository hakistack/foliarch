//! Types shared by every Foliarch crate: physical units, resource limits,
//! diagnostics, errors and the semantic document models.

mod base64;
pub mod calendar;
pub mod changes;
pub mod chart;
mod diagnostics;
pub mod diagram;
pub mod drawing;
pub mod equation;
mod error;
pub mod excel;
pub mod field;
pub mod flow;
pub mod geometry;
mod limits;
pub mod math;
mod number_format;
pub mod scan;
pub mod sheet;
pub mod slide;
mod units;
pub mod word;

pub use base64::decode_base64;
pub use diagnostics::{Diagnostic, DiagnosticKind, Diagnostics};
pub use error::{Error, Result, TemplateProblem};
pub use limits::Limits;
pub use units::Twips;
