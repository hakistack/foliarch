//! What settings, requests and reports in JSON mean.

use std::path::Path;
use std::time::Duration;

use oficrab::{
    ConvertOptions, DiagnosticKind, Diagnostics, Engine, Error, Format, Limits, Moment, Report,
};
use serde_json::{Value, json};

/// A report about something that did not work.
pub(crate) fn failure(error: &str, message: &str) -> Value {
    json!({ "ok": false, "error": error, "message": message, "diagnostics": [] })
}

fn wrong(message: &str) -> Value {
    failure("invalid-argument", message)
}

/// Reads an object whose members all have a known name.
fn read(content: &[u8], known: &[&str]) -> Result<Value, Value> {
    let value: Value = serde_json::from_slice(content).map_err(|e| wrong(&e.to_string()))?;
    let members = value.as_object().ok_or_else(|| wrong("not an object"))?;
    match members.keys().find(|name| !known.contains(&name.as_str())) {
        Some(name) => Err(wrong(&format!("{name} is unknown"))),
        None => Ok(value),
    }
}

/// A member, if it is there and not null. It is an error if it has another type.
fn member<'a, T>(
    from: &'a Value,
    name: &str,
    get: impl FnOnce(&'a Value) -> Option<T>,
) -> Result<Option<T>, Value> {
    match from.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => match get(value) {
            Some(value) => Ok(Some(value)),
            None => Err(wrong(&format!("{name} has a wrong value"))),
        },
    }
}

/// Creates an engine with some settings.
pub(crate) fn engine(settings: &[u8]) -> Result<Engine, Value> {
    let all = read(
        settings,
        &[
            "system_fonts",
            "font_directories",
            "reading_models",
            "max_input_bytes",
            "max_expanded_bytes",
            "max_pages",
            "max_milliseconds",
        ],
    )?;
    let mut limits = Limits::default();
    if let Some(max) = member(&all, "max_input_bytes", Value::as_u64)? {
        limits.max_input_bytes = max;
    }
    if let Some(max) = member(&all, "max_expanded_bytes", Value::as_u64)? {
        limits.max_expanded_bytes = max;
    }
    if let Some(max) = member(&all, "max_pages", Value::as_u64)? {
        limits.max_pages = usize::try_from(max).unwrap_or(usize::MAX);
    }
    let max = member(&all, "max_milliseconds", Value::as_u64)?;
    limits.max_duration = max.map(Duration::from_millis);

    let system_fonts = member(&all, "system_fonts", Value::as_bool)?;
    let mut builder = Engine::builder()
        .limits(limits)
        .system_fonts(system_fonts.unwrap_or(true));
    for directory in member(&all, "font_directories", Value::as_array)?
        .into_iter()
        .flatten()
    {
        let directory = directory.as_str();
        builder = builder.font_directory(directory.ok_or_else(|| wrong("a directory is no text"))?);
    }
    if let Some(models) = member(&all, "reading_models", Value::as_str)? {
        builder = builder.reading_models(models);
    }
    Ok(builder.build())
}

/// Converts what a request asks for. Returns the output, which is empty if it went to a
/// file, and the report.
pub(crate) fn convert(
    engine: &Engine,
    request: &[u8],
    input: &[u8],
) -> Result<(Vec<u8>, Value), Value> {
    let all = read(
        request,
        &[
            "to",
            "from",
            "strict",
            "overwrite",
            "accept_changes",
            "file_name",
            "folder",
            "now",
            "input_path",
            "output_path",
        ],
    )?;
    let text = |name| member(&all, name, Value::as_str);
    let is_on = |name| member(&all, name, Value::as_bool).map(|on| on.unwrap_or(false));
    let format = |name| member(&all, name, |value| Format::from_extension(value.as_str()?));

    let mut options = ConvertOptions::new(format("to")?.ok_or_else(|| wrong("to is missing"))?)
        .strict(is_on("strict")?)
        .overwrite(is_on("overwrite")?)
        .accept_changes(is_on("accept_changes")?);
    options.from = format("from")?;
    options.file_name = text("file_name")?.map(str::to_owned);
    options.folder = text("folder")?.map(str::to_owned);
    options.now = member(&all, "now", |value| Moment::parse(value.as_str()?))?;

    let done = match (text("input_path")?, text("output_path")?) {
        (Some(input), Some(output)) => engine
            .convert_file(Path::new(input), Path::new(output), &options)
            .map(|report| (Vec::new(), report)),
        (None, None) => engine.convert(input, &options),
        _ => return Err(wrong("one of the two paths is missing")),
    };
    match done {
        Ok((output, report)) => Ok((output, success(&report))),
        Err(error) => Err(json!({
            "ok": false,
            "error": kind(&error),
            "message": error.to_string(),
            "diagnostics": match &error {
                Error::Strict(found) => list(found),
                _ => json!([]),
            },
        })),
    }
}

fn success(report: &Report) -> Value {
    json!({
        "ok": true,
        "from": report.from.extension(),
        "to": report.to.extension(),
        "pages": report.pages,
        "milliseconds": report.duration.as_secs_f64() * 1000.0,
        "diagnostics": list(&report.diagnostics),
    })
}

fn kind(error: &Error) -> &'static str {
    match error {
        Error::Io(_) => "io",
        Error::UnknownFormat(_) => "unknown-format",
        Error::UnsupportedConversion { .. } => "unsupported-conversion",
        Error::Encrypted => "encrypted",
        Error::InvalidDocument { .. } => "invalid-document",
        Error::LimitExceeded { .. } => "limit-exceeded",
        Error::NoFont(_) => "no-font",
        Error::Recognition(_) => "recognition",
        Error::Export { .. } => "export",
        Error::Strict(_) => "strict",
        _ => "internal",
    }
}

fn list(diagnostics: &Diagnostics) -> Value {
    let items = diagnostics.iter().map(|found| {
        let kind = match found.kind {
            DiagnosticKind::Unsupported => "unsupported",
            DiagnosticKind::Approximated => "approximated",
            DiagnosticKind::FontSubstitution => "font-substitution",
            DiagnosticKind::Malformed => "malformed",
            _ => "other",
        };
        json!({
            "kind": kind,
            "code": found.code,
            "message": found.message,
            "count": found.count,
        })
    });
    items.collect()
}
