//! The C interface of Foliarch, for SDKs in other languages.
//!
//! Settings, requests and reports are JSON in UTF-8, so that a new option does not
//! change the functions. An SDK creates an engine, converts with it from any number
//! of threads, and frees it:
//!
//! ```c
//! typedef struct { uint8_t *data; size_t len; } Buffer;
//!
//! void *foliarch_engine_new(const uint8_t *settings, size_t len, Buffer *report);
//! void foliarch_convert(const void *engine, const uint8_t *request, size_t request_len,
//!                      const uint8_t *input, size_t input_len,
//!                      Buffer *output, Buffer *report);
//! void foliarch_write_document(const void *engine, const uint8_t *document,
//!                             size_t document_len, const uint8_t *files,
//!                             size_t files_len, Buffer *output, Buffer *report);
//! void foliarch_draw_page(const void *engine, const uint8_t *request, size_t request_len,
//!                        const uint8_t *pdf, size_t pdf_len,
//!                        Buffer *output, Buffer *report);
//! void foliarch_write_html(const void *engine, const void *stop, const uint8_t *request,
//!                         size_t request_len, const uint8_t *html, size_t html_len,
//!                         Buffer *output, Buffer *report);
//! void *foliarch_template_new(const void *engine, const uint8_t *request, size_t request_len,
//!                            const uint8_t *source, size_t source_len, Buffer *report);
//! void foliarch_template_render(const void *engine, const void *template, const void *stop,
//!                              const uint8_t *request, size_t request_len,
//!                              const uint8_t *data, size_t data_len,
//!                              Buffer *output, Buffer *report);
//! void foliarch_template_free(void *template);
//! void *foliarch_stop_new(void);
//! void foliarch_stop_request(const void *stop);
//! void foliarch_stop_free(void *stop);
//! void foliarch_engine_free(void *engine);
//! void foliarch_buffer_free(Buffer buffer);
//! ```
//!
//! Settings, all optional: `system_fonts`, `font_directories`, `reading_models`,
//! `max_input_bytes`, `max_expanded_bytes`, `max_pages`, `max_milliseconds`.
//!
//! A request needs `to`, a file extension. Optional are `from`, `strict`, `overwrite`,
//! `accept_changes`, `file_name`, `folder`, `assets`, `now`, `standards`, `title` and
//! `language`. With `input_path` and
//! `output_path` it converts a file, and `input` and `output` stay empty.
//!
//! A document for `foliarch_write_document` is described in `document.rs`. A request to
//! draw a page as PNG has its number from 0 as `page`, and `dots_per_inch`.
//!
//! Requests about HTML and templates are described in `template.rs`. A `stop` can be null.
//! With one, another thread can end the work through `foliarch_stop_request`.
//!
//! A report has `ok`. If it is true, `from`, `to`, `pages` and `milliseconds` follow, as
//! far as the function knows them, otherwise `error` and `message`. Both have
//! `diagnostics`. An error in a template also has `problems` with their places.

mod document;
mod request;
mod template;

use std::ptr;

use foliarch::Engine;
use foliarch::html::Stop;
use serde_json::Value;

use crate::template::Template;

/// Bytes that this library allocated and [`foliarch_buffer_free`] frees.
#[repr(C)]
#[derive(Debug)]
pub struct Buffer {
    data: *mut u8,
    len: usize,
}

impl Buffer {
    const EMPTY: Self = Self {
        data: ptr::null_mut(),
        len: 0,
    };

    fn new(bytes: Vec<u8>) -> Self {
        if bytes.is_empty() {
            return Self::EMPTY;
        }
        let len = bytes.len();
        let data = Box::into_raw(bytes.into_boxed_slice()).cast();
        Self { data, len }
    }
}

/// Stack for a conversion. Callers can have less than nested documents need, and a
/// stack that overflows would end their process.
const STACK: usize = 32 << 20;

/// Runs something on a stack of its own. A panic becomes an error, as it must not
/// reach a caller in another language.
fn guarded<T: Send>(work: impl FnOnce() -> Result<T, Value> + Send) -> Result<T, Value> {
    let failed = |message: &str| Err(request::failure("internal", message));
    std::thread::scope(|scope| {
        let thread = std::thread::Builder::new().name("foliarch".into());
        match thread.stack_size(STACK).spawn_scoped(scope, work) {
            Ok(thread) => thread
                .join()
                .unwrap_or_else(|_| failed("the conversion stopped at an error in Foliarch")),
            Err(error) => failed(&format!("no thread for the conversion: {error}")),
        }
    })
}

/// The bytes that a caller passed; none for a null pointer.
///
/// # Safety
///
/// Unless `data` is null, `len` bytes from it on have to be readable and stay unchanged
/// for `'a`, and `len` must not be larger than `isize::MAX`.
unsafe fn bytes<'a>(data: *const u8, len: usize) -> &'a [u8] {
    if data.is_null() {
        return &[];
    }
    // SAFETY: the pointer is not null, bytes have no alignment, and the caller vouches
    // for the length and that nobody writes to them.
    unsafe { std::slice::from_raw_parts(data, len) }
}

/// Gives a buffer to the caller, unless the pointer is null.
///
/// # Safety
///
/// Unless `place` is null, it has to be valid for writing a [`Buffer`] and aligned.
unsafe fn give(place: *mut Buffer, content: Vec<u8>) {
    if !place.is_null() {
        // SAFETY: the pointer is not null, and the caller vouches for the rest. `write`
        // does not read what was there, so that it can be uninitialized.
        unsafe { place.write(Buffer::new(content)) };
    }
}

/// Runs some work for a caller. From a request and its input it makes the output and the
/// report, or a report about what went wrong.
///
/// # Safety
///
/// `engine` has to be null or come from [`foliarch_engine_new`], and it must not be freed
/// during the call. `request` and `input` are pointers with their lengths, as for
/// [`bytes`]. `output` and `report` have to be as for [`give`].
unsafe fn run(
    work: impl FnOnce(&Engine, &[u8], &[u8]) -> Result<(Vec<u8>, Value), Value> + Send,
    engine: *const Engine,
    request: (*const u8, usize),
    input: (*const u8, usize),
    output: *mut Buffer,
    report: *mut Buffer,
) {
    // SAFETY: the caller vouches that the engine is null or alive. An engine is only
    // read, and it is `Sync`, so that other threads can use it.
    let engine = unsafe { engine.as_ref() };
    // SAFETY: the caller vouches for the pointers and the lengths.
    let (request, input) = unsafe { (bytes(request.0, request.1), bytes(input.0, input.1)) };
    let work = || match engine {
        Some(engine) => work(engine, request, input),
        None => Err(request::failure("internal", "there is no engine")),
    };
    let (content, found) = guarded(work).unwrap_or_else(|found| (Vec::new(), found));
    // SAFETY: the caller vouches for the pointers.
    unsafe {
        give(output, content);
        give(report, found.to_string().into_bytes());
    }
}

/// Creates an engine. Returns null if the settings are wrong; `report` says why.
///
/// # Safety
///
/// `settings` has to be null or point to `len` readable bytes that nobody changes during
/// the call, and `report` has to be null or valid for writing a [`Buffer`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn foliarch_engine_new(
    settings: *const u8,
    len: usize,
    report: *mut Buffer,
) -> *mut Engine {
    // SAFETY: the caller vouches for the pointer and the length.
    let settings = unsafe { bytes(settings, len) };
    let (engine, found) = match guarded(|| request::engine(settings)) {
        Ok(engine) => (Box::into_raw(Box::new(engine)), Vec::new()),
        Err(found) => (ptr::null_mut(), found.to_string().into_bytes()),
    };
    // SAFETY: the caller vouches for the pointer.
    unsafe { give(report, found) };
    engine
}

/// Converts a document. Many threads can use one engine at the same time.
///
/// # Safety
///
/// `engine` has to be null or come from [`foliarch_engine_new`], and it must not be freed
/// during the call. `request` and `input` have to be null or point to as many readable
/// bytes as the number after them says, which nobody changes during the call. `output`
/// and `report` have to be null or valid for writing a [`Buffer`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn foliarch_convert(
    engine: *const Engine,
    request: *const u8,
    request_len: usize,
    input: *const u8,
    input_len: usize,
    output: *mut Buffer,
    report: *mut Buffer,
) {
    let [request, input] = [(request, request_len), (input, input_len)];
    // SAFETY: the caller vouches for the same.
    unsafe { run(request::convert, engine, request, input, output, report) };
}

/// Makes a PDF file of a document that is described in JSON. `images` has the files that
/// the document shows, one after the other.
///
/// # Safety
///
/// As for [`foliarch_convert`], with the document as request and the files in it as input.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn foliarch_write_document(
    engine: *const Engine,
    document: *const u8,
    document_len: usize,
    files: *const u8,
    files_len: usize,
    output: *mut Buffer,
    report: *mut Buffer,
) {
    let [document, files] = [(document, document_len), (files, files_len)];
    // SAFETY: the caller vouches for the same.
    unsafe {
        run(
            request::write_document,
            engine,
            document,
            files,
            output,
            report,
        )
    };
}

/// Draws a page of a PDF file as PNG.
///
/// # Safety
///
/// As for [`foliarch_convert`], with the PDF file as input.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn foliarch_draw_page(
    engine: *const Engine,
    request: *const u8,
    request_len: usize,
    pdf: *const u8,
    pdf_len: usize,
    output: *mut Buffer,
    report: *mut Buffer,
) {
    let [request, pdf] = [(request, request_len), (pdf, pdf_len)];
    // SAFETY: the caller vouches for the same.
    unsafe { run(request::draw_page, engine, request, pdf, output, report) };
}

/// Makes a PDF file of HTML.
///
/// # Safety
///
/// As for [`foliarch_convert`], with the HTML as input. `stop` has to be null or come from
/// [`foliarch_stop_new`], and it must not be freed during the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn foliarch_write_html(
    engine: *const Engine,
    stop: *const Stop,
    request: *const u8,
    request_len: usize,
    html: *const u8,
    html_len: usize,
    output: *mut Buffer,
    report: *mut Buffer,
) {
    // SAFETY: the caller vouches that it is null or alive. It is only read and is `Sync`.
    let stop = unsafe { stop.as_ref() };
    let work = |engine: &Engine, request: &[u8], html: &[u8]| {
        template::write_html(engine, stop, request, html)
    };
    let [request, html] = [(request, request_len), (html, html_len)];
    // SAFETY: the caller vouches for the same.
    unsafe { run(work, engine, request, html, output, report) };
}

/// Compiles a template. Returns null if it is wrong; `report` says why.
///
/// # Safety
///
/// As for [`foliarch_convert`], with the template as input.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn foliarch_template_new(
    engine: *const Engine,
    request: *const u8,
    request_len: usize,
    source: *const u8,
    source_len: usize,
    report: *mut Buffer,
) -> *mut Template {
    let mut made = None;
    let work = |engine: &Engine, request: &[u8], source: &[u8]| {
        made = Some(template::compile(engine, request, source)?);
        Ok((
            Vec::new(),
            serde_json::json!({ "ok": true, "diagnostics": [] }),
        ))
    };
    let [request, source] = [(request, request_len), (source, source_len)];
    // SAFETY: the caller vouches for the same, and a null pointer is allowed as output.
    unsafe { run(work, engine, request, source, ptr::null_mut(), report) };
    made.map_or(ptr::null_mut(), |made| Box::into_raw(Box::new(made)))
}

/// Fills a template with data in JSON. Many threads can use one template at the same time.
///
/// # Safety
///
/// As for [`foliarch_write_html`], with the data as input. `template` has to be null or come
/// from [`foliarch_template_new`], and it must not be freed during the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn foliarch_template_render(
    engine: *const Engine,
    template: *const Template,
    stop: *const Stop,
    request: *const u8,
    request_len: usize,
    data: *const u8,
    data_len: usize,
    output: *mut Buffer,
    report: *mut Buffer,
) {
    // SAFETY: the caller vouches that both are null or alive. They are only read and are
    // `Sync`.
    let (template, stop) = unsafe { (template.as_ref(), stop.as_ref()) };
    let work = |engine: &Engine, request: &[u8], data: &[u8]| match template {
        Some(template) => template::render(engine, template, stop, request, data),
        None => Err(request::failure("internal", "there is no template")),
    };
    let [request, data] = [(request, request_len), (data, data_len)];
    // SAFETY: the caller vouches for the same.
    unsafe { run(work, engine, request, data, output, report) };
}

/// Frees a template.
///
/// # Safety
///
/// `template` has to be null or come from [`foliarch_template_new`]. It must not be in use or
/// be used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn foliarch_template_free(template: *mut Template) {
    if !template.is_null() {
        // SAFETY: `foliarch_template_new` made the pointer from a box, and the caller
        // vouches that this is the only call with it.
        drop(unsafe { Box::from_raw(template) });
    }
}

/// Creates what ends work that is running.
#[unsafe(no_mangle)]
pub extern "C" fn foliarch_stop_new() -> *mut Stop {
    Box::into_raw(Box::default())
}

/// Ends the work that was started with a stop. It can be called from any thread.
///
/// # Safety
///
/// `stop` has to be null or come from [`foliarch_stop_new`], and it must not be freed during
/// the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn foliarch_stop_request(stop: *const Stop) {
    // SAFETY: the caller vouches that it is null or alive. It is only read and is `Sync`.
    if let Some(stop) = unsafe { stop.as_ref() } {
        stop.stop();
    }
}

/// Frees a stop.
///
/// # Safety
///
/// `stop` has to be null or come from [`foliarch_stop_new`]. It must not be in use or be used
/// again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn foliarch_stop_free(stop: *mut Stop) {
    if !stop.is_null() {
        // SAFETY: `foliarch_stop_new` made the pointer from a box, and the caller vouches
        // that this is the only call with it.
        drop(unsafe { Box::from_raw(stop) });
    }
}

/// Frees an engine.
///
/// # Safety
///
/// `engine` has to be null or come from [`foliarch_engine_new`]. It must not be in use or
/// be used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn foliarch_engine_free(engine: *mut Engine) {
    if !engine.is_null() {
        // SAFETY: `foliarch_engine_new` made the pointer from a box, and the caller
        // vouches that this is the only call with it.
        drop(unsafe { Box::from_raw(engine) });
    }
}

/// Frees the bytes of a buffer.
///
/// # Safety
///
/// `buffer` has to be as this library wrote it. Its bytes must not be used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn foliarch_buffer_free(buffer: Buffer) {
    if !buffer.data.is_null() {
        let all = ptr::slice_from_raw_parts_mut(buffer.data, buffer.len);
        // SAFETY: `Buffer::new` made the pointer from a boxed slice of this length, and
        // the caller vouches that this is the only call with it.
        drop(unsafe { Box::from_raw(all) });
    }
}
