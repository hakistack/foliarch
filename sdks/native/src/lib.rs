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
//!                             size_t document_len, const uint8_t *images,
//!                             size_t images_len, Buffer *output, Buffer *report);
//! void foliarch_draw_page(const void *engine, const uint8_t *request, size_t request_len,
//!                        const uint8_t *pdf, size_t pdf_len,
//!                        Buffer *output, Buffer *report);
//! void foliarch_engine_free(void *engine);
//! void foliarch_buffer_free(Buffer buffer);
//! ```
//!
//! Settings, all optional: `system_fonts`, `font_directories`, `reading_models`,
//! `max_input_bytes`, `max_expanded_bytes`, `max_pages`, `max_milliseconds`.
//!
//! A request needs `to`, a file extension. Optional are `from`, `strict`, `overwrite`,
//! `accept_changes`, `file_name`, `folder` and `now`. With `input_path` and
//! `output_path` it converts a file, and `input` and `output` stay empty.
//!
//! A document for `foliarch_write_document` is described in `document.rs`. A request to
//! draw a page as PNG has its number from 0 as `page`, and `dots_per_inch`.
//!
//! A report has `ok`. If it is true, `from`, `to`, `pages` and `milliseconds` follow, as
//! far as the function knows them, otherwise `error` and `message`. Both have
//! `diagnostics`.

mod document;
mod request;

use std::ptr;

use foliarch::Engine;
use serde_json::Value;

/// Bytes that this library allocated and [`foliarch_buffer_free`] frees.
#[repr(C)]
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
/// for `'a`.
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

/// What an engine does with a request and its input: the output and the report, or a
/// report about what went wrong.
type Work = fn(&Engine, &[u8], &[u8]) -> Result<(Vec<u8>, Value), Value>;

/// Runs some work for a caller.
///
/// # Safety
///
/// `engine` has to be null or come from [`foliarch_engine_new`], and it must not be freed
/// during the call. `request` and `input` are pointers with their lengths, as for
/// [`bytes`]. `output` and `report` have to be as for [`give`].
unsafe fn run(
    work: Work,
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
/// As for [`foliarch_convert`], with the document as request and the images as input.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn foliarch_write_document(
    engine: *const Engine,
    document: *const u8,
    document_len: usize,
    images: *const u8,
    images_len: usize,
    output: *mut Buffer,
    report: *mut Buffer,
) {
    let [document, images] = [(document, document_len), (images, images_len)];
    // SAFETY: the caller vouches for the same.
    unsafe {
        run(
            request::write_document,
            engine,
            document,
            images,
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
