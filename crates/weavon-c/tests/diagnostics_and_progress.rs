//! Tests of `weavon_convert_with_diagnostics`: the warnings of a conversion
//! that succeeds, the stage events, and the callers of the 0.3.2 header.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "a failed step stops the test with a panic"
)]
#![allow(unsafe_code, reason = "calls the C ABI of `weavon-c`")]

use std::ffi::{CStr, CString, c_char, c_void};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr;
use std::thread::ThreadId;

use weavon_c::{
    WEAVON_ERR_CANCELLED, WEAVON_ERR_CONVERT, WEAVON_ERR_INVALID_ARG, WEAVON_ERR_TIMEOUT,
    WEAVON_ERR_UTF8, WEAVON_MODE_COMPAT_PANDOC_3_14, WEAVON_OK, WEAVON_SEVERITY_ERROR,
    WEAVON_SEVERITY_WARNING, WeavonCancelToken, WeavonConvertOptions, WeavonDiagnostic,
    WeavonDiagnostics, WeavonProgressEvent, WeavonResult, WeavonSpan, weavon_cancel_token_cancel,
    weavon_cancel_token_free, weavon_cancel_token_new, weavon_convert, weavon_convert_ex,
    weavon_convert_options_default, weavon_convert_with_diagnostics, weavon_diagnostics_count,
    weavon_diagnostics_free, weavon_diagnostics_get, weavon_result_free,
};

const CROSSREF: &[u8] = b"See @fig:none.\n";
const BAD_DIAGRAM: &[u8] =
    "# \u{e9}t\u{e9}\r\n\r\n```mermaid\r\nnot a diagram\r\n```\r\n".as_bytes();

#[derive(Debug, PartialEq)]
struct Place {
    file: String,
    bytes: (u32, u32),
    start: (u32, u32),
    end: (u32, u32),
}

#[derive(Debug, PartialEq)]
struct Found {
    severity: i32,
    code: String,
    message: String,
    span: Option<Place>,
    help: Option<String>,
}

#[derive(Debug, PartialEq)]
struct Event {
    sequence: u64,
    stage: String,
    message: Option<String>,
}

#[derive(Debug)]
struct Taken {
    status: i32,
    data: Vec<u8>,
    error: Option<String>,
}

fn text(pointer: *const c_char) -> Option<String> {
    // SAFETY: each caller gives null or a C string that is alive.
    (!pointer.is_null()).then(|| {
        unsafe { CStr::from_ptr(pointer) }
            .to_str()
            .unwrap()
            .to_owned()
    })
}

fn take(mut result: WeavonResult) -> Taken {
    let taken = Taken {
        status: result.status,
        data: if result.data.is_null() {
            Vec::new()
        } else {
            // SAFETY: a result with data holds `len` bytes.
            unsafe { std::slice::from_raw_parts(result.data, result.len) }.to_vec()
        },
        error: text(result.error),
    };
    // SAFETY: the result came from this library.
    unsafe { weavon_result_free(&raw mut result) };
    taken
}

fn place(span: &WeavonSpan) -> Place {
    Place {
        file: text(span.file).unwrap(),
        bytes: (span.start_byte, span.end_byte),
        start: (span.start_line, span.start_column),
        end: (span.end_line, span.end_column),
    }
}

fn drain(list: *mut WeavonDiagnostics) -> Vec<Found> {
    // SAFETY: `list` is null or came from the library, and each item is read
    // before the release.
    unsafe {
        let count = weavon_diagnostics_count(list);
        let found = (0..count)
            .map(|index| {
                let item = weavon_diagnostics_get(list, index)
                    .as_ref()
                    .expect("an item below the count");
                assert_eq!(item.struct_size, std::mem::size_of::<WeavonDiagnostic>());
                assert_eq!(item.secondary.is_null(), item.secondary_len == 0);
                Found {
                    severity: item.severity,
                    code: text(item.code).unwrap(),
                    message: text(item.message).unwrap(),
                    span: item.span.as_ref().map(place),
                    help: text(item.help),
                }
            })
            .collect();
        assert!(weavon_diagnostics_get(list, count).is_null());
        assert!(weavon_diagnostics_get(list, usize::MAX).is_null());
        weavon_diagnostics_free(list);
        found
    }
}

struct Watcher {
    events: Vec<Event>,
    threads: Vec<ThreadId>,
    cancel_at: Option<(&'static str, *mut WeavonCancelToken)>,
    nested: bool,
}

impl Watcher {
    fn new() -> Self {
        Watcher {
            events: Vec::new(),
            threads: Vec::new(),
            cancel_at: None,
            nested: false,
        }
    }

    fn stages(&self) -> Vec<&str> {
        self.events.iter().map(|event| &*event.stage).collect()
    }
}

unsafe extern "C" fn watch(event: *const WeavonProgressEvent, user_data: *mut c_void) {
    // SAFETY: the library gives a valid event, and each test gives a live
    // `Watcher` that nothing else uses during the call.
    let (event, watcher) = unsafe { (&*event, &mut *user_data.cast::<Watcher>()) };
    assert_eq!(
        event.struct_size,
        std::mem::size_of::<WeavonProgressEvent>()
    );
    let stage = text(event.stage).unwrap();
    watcher.threads.push(std::thread::current().id());
    if let Some((_, token)) = watcher.cancel_at.filter(|(at, _)| *at == stage) {
        // SAFETY: the token is alive for the whole call.
        unsafe { weavon_cancel_token_cancel(token) };
    }
    if watcher.nested {
        let mut inner = Watcher::new();
        let (taken, found) = run(
            CROSSREF,
            "markdown+x_crossref",
            "html",
            None,
            Some(&mut inner),
        );
        assert_eq!((taken.status, found.len()), (WEAVON_OK, 1));
        assert_eq!(inner.stages(), ["read", "crossref", "write"]);
    }
    watcher.events.push(Event {
        sequence: event.sequence,
        stage,
        message: text(event.message),
    });
}

fn run(
    input: &[u8],
    from: &str,
    to: &str,
    options: Option<&WeavonConvertOptions>,
    watcher: Option<&mut Watcher>,
) -> (Taken, Vec<Found>) {
    let (from, to) = (CString::new(from).unwrap(), CString::new(to).unwrap());
    let mut list = ptr::null_mut();
    let user_data: *mut c_void =
        watcher.map_or(ptr::null_mut(), |watcher| ptr::from_mut(watcher).cast());
    // SAFETY: each pointer is null or alive for the call, and `watch` accepts
    // `user_data`.
    let result = unsafe {
        weavon_convert_with_diagnostics(
            input.as_ptr(),
            input.len(),
            from.as_ptr(),
            to.as_ptr(),
            options.map_or(ptr::null(), ptr::from_ref),
            ptr::null(),
            0,
            if user_data.is_null() {
                None
            } else {
                Some(watch)
            },
            user_data,
            &raw mut list,
        )
    };
    (take(result), drain(list))
}

#[test]
fn a_successful_conversion_gives_its_structured_warnings() {
    let (taken, found) = run(CROSSREF, "markdown+x_crossref", "html", None, None);
    assert_eq!(taken.status, WEAVON_OK, "{taken:?}");
    assert!(!taken.data.is_empty() && taken.error.is_none());
    assert_eq!(
        found,
        [Found {
            severity: WEAVON_SEVERITY_WARNING,
            code: "W_CROSSREF_UNRESOLVED".to_owned(),
            message: "the cross-reference @fig:none has no target".to_owned(),
            span: None,
            help: Some(
                "add the label {#fig:none} to a figure, table, equation, listing or heading"
                    .to_owned()
            ),
        }]
    );
}

#[test]
fn a_warning_with_a_place_gives_bytes_lines_and_columns() {
    let (taken, found) = run(BAD_DIAGRAM, "markdown+x_diagrams", "html", None, None);
    assert_eq!(taken.status, WEAVON_OK, "{taken:?}");
    let [warning] = &found[..] else {
        panic!("{found:?}");
    };
    assert_eq!(warning.severity, WEAVON_SEVERITY_WARNING);
    let span = warning.span.as_ref().expect("the diagram has a place");
    let read = String::from_utf8(BAD_DIAGRAM.to_vec())
        .unwrap()
        .replace("\r\n", "\n");
    let start = read.find("not a diagram").unwrap();
    assert_eq!(span.file, "");
    assert_eq!(span.bytes.0 as usize, start);
    assert!(read[start..span.bytes.1 as usize].starts_with("not a diagram"));
    assert_eq!(span.start, (4, 1));
    assert!(span.end > span.start, "{span:?}");
}

#[test]
fn a_document_without_problems_gives_an_empty_list() {
    let input = b"# Hi\n";
    let mut list = ptr::null_mut();
    // SAFETY: each pointer is null or alive for the call.
    let result = unsafe {
        weavon_convert_with_diagnostics(
            input.as_ptr(),
            input.len(),
            c"markdown".as_ptr(),
            c"html".as_ptr(),
            ptr::null(),
            ptr::null(),
            0,
            None,
            ptr::null_mut(),
            &raw mut list,
        )
    };
    assert_eq!(take(result).data, b"<h1 id=\"hi\">Hi</h1>\n");
    assert!(!list.is_null());
    assert_eq!(drain(list), []);
}

#[test]
fn each_stage_gives_one_event_in_order_on_the_thread_of_the_caller() {
    for (input, from, to, stages) in [
        (CROSSREF, "markdown", "html", &["read", "write"][..]),
        (CROSSREF, "markdown", "docx", &["read", "write"]),
        (CROSSREF, "markdown", "pdf", &["read", "write"]),
        (
            CROSSREF,
            "markdown+x_include+x_crossref",
            "html",
            &["read", "include", "crossref", "write"],
        ),
    ] {
        let mut watcher = Watcher::new();
        let (taken, _) = run(input, from, to, None, Some(&mut watcher));
        assert_eq!(taken.status, WEAVON_OK, "{from} to {to}: {:?}", taken.error);
        assert_eq!(watcher.stages(), stages, "{from} to {to}");
        for (index, event) in watcher.events.iter().enumerate() {
            assert_eq!(event.sequence, index as u64);
            assert_eq!(event.message, None);
        }
        let caller = std::thread::current().id();
        assert!(watcher.threads.iter().all(|thread| *thread == caller));
    }
}

#[test]
fn the_callback_and_the_list_do_not_change_the_output() {
    for (from, to) in [("markdown+x_crossref", "html"), ("markdown", "pdf")] {
        let (from_c, to_c) = (CString::new(from).unwrap(), CString::new(to).unwrap());
        // SAFETY: the pointers come from a live slice and C strings.
        let plain = take(unsafe {
            weavon_convert(
                CROSSREF.as_ptr(),
                CROSSREF.len(),
                from_c.as_ptr(),
                to_c.as_ptr(),
                0,
            )
        });
        let (watched, _) = run(CROSSREF, from, to, None, Some(&mut Watcher::new()));
        assert_eq!(plain.status, WEAVON_OK);
        assert!(plain.data == watched.data, "{from} to {to}");
    }
}

#[test]
fn a_callback_can_convert_a_different_document() {
    let mut watcher = Watcher::new();
    watcher.nested = true;
    let (taken, found) = run(
        CROSSREF,
        "markdown+x_crossref",
        "html",
        None,
        Some(&mut watcher),
    );
    assert_eq!((taken.status, found.len()), (WEAVON_OK, 1));
    assert_eq!(watcher.stages(), ["read", "crossref", "write"]);
}

#[test]
fn a_cancel_from_the_callback_stops_the_conversion_before_the_next_stage() {
    for (to, stage, seen) in [
        ("html", "read", &["read"][..]),
        ("html", "write", &["read", "crossref", "write"]),
        ("pdf", "read", &["read"]),
        ("pdf", "write", &["read", "crossref", "write"]),
    ] {
        let token = weavon_cancel_token_new();
        let mut options = weavon_convert_options_default();
        options.cancel_token = token;
        let mut watcher = Watcher::new();
        watcher.cancel_at = Some((stage, token));
        let from = "markdown+x_crossref";
        let (taken, _) = run(CROSSREF, from, to, Some(&options), Some(&mut watcher));
        assert_eq!(taken.status, WEAVON_ERR_CANCELLED, "{to} at {stage}");
        assert!(taken.data.is_empty() && taken.error.is_some());
        assert_eq!(watcher.stages(), seen, "{to} at {stage}");
        // SAFETY: the call returned, so nothing uses the token.
        unsafe { weavon_cancel_token_free(token) };
    }
}

#[test]
fn the_time_in_the_callback_counts_for_the_timeout() {
    unsafe extern "C" fn wait(_: *const WeavonProgressEvent, _: *mut c_void) {
        std::thread::sleep(std::time::Duration::from_millis(60));
    }
    let mut options = weavon_convert_options_default();
    options.timeout_ms = 50;
    // SAFETY: each pointer is null or alive for the call.
    let taken = take(unsafe {
        weavon_convert_with_diagnostics(
            CROSSREF.as_ptr(),
            CROSSREF.len(),
            c"markdown".as_ptr(),
            c"html".as_ptr(),
            &raw const options,
            ptr::null(),
            0,
            Some(wait),
            ptr::null_mut(),
            ptr::null_mut(),
        )
    });
    assert_eq!(taken.status, WEAVON_ERR_TIMEOUT, "{taken:?}");
}

#[test]
fn a_conversion_that_fails_gives_the_diagnostics_before_the_error() {
    let input = b"!include no-such.md\n";
    let (taken, found) = run(input, "markdown+x_include", "html", None, None);
    assert_eq!(taken.status, WEAVON_ERR_CONVERT, "{taken:?}");
    let [error] = &found[..] else {
        panic!("{found:?}");
    };
    assert_eq!(
        (error.severity, &*error.code),
        (WEAVON_SEVERITY_ERROR, "E_INCLUDE_READ")
    );
    assert_eq!(taken.error.as_ref(), Some(&error.message));
}

#[test]
fn a_wrong_argument_gives_no_event_and_a_null_list() {
    let mut old = weavon_convert_options_default();
    old.struct_size = 16;
    let mut mode = weavon_convert_options_default();
    mode.mode = 9;
    let utf8 = [0xFF_u8, 0];
    let (html, bad_utf8) = (c"html".as_ptr(), utf8.as_ptr().cast::<c_char>());
    for (length, to, options, status) in [
        (3, html, ptr::null(), WEAVON_ERR_INVALID_ARG),
        (0, ptr::null(), ptr::null(), WEAVON_ERR_INVALID_ARG),
        (0, bad_utf8, ptr::null(), WEAVON_ERR_UTF8),
        (0, html, &raw const old, WEAVON_ERR_INVALID_ARG),
        (0, html, &raw const mode, WEAVON_ERR_INVALID_ARG),
    ] {
        let mut watcher = Watcher::new();
        let mut list = ptr::dangling_mut::<WeavonDiagnostics>();
        // SAFETY: the library refuses each wrong argument before a read
        // through it, and it does not read the old value of `list`.
        let result = unsafe {
            weavon_convert_with_diagnostics(
                ptr::null(),
                length,
                ptr::null(),
                to,
                options,
                ptr::null(),
                0,
                Some(watch),
                (&raw mut watcher).cast(),
                &raw mut list,
            )
        };
        assert_eq!(take(result).status, status);
        assert!(list.is_null());
        assert_eq!(watcher.events, []);
    }
}

#[test]
fn an_image_that_a_pdf_cannot_show_gives_a_place_outside_the_input() {
    let input = b"# T\n\n![the alt](missing.png) end.\n";
    let (taken, found) = run(input, "markdown", "pdf", None, None);
    assert_eq!(taken.status, WEAVON_OK, "{:?}", taken.error);
    let [warning] = &found[..] else {
        panic!("{found:?}");
    };
    assert_eq!(warning.code, "W_PDF_IMAGE_FALLBACK");
    let span = warning.span.as_ref().expect("the alt text has a place");
    assert_eq!((&*span.file, span.start), ("missing.png", (1, 1)));
}

#[test]
fn an_unknown_math_method_gives_a_list_to_release() {
    let mut options = weavon_convert_options_default();
    options.math_method = c"nope".as_ptr();
    let mut list = ptr::null_mut();
    // SAFETY: each pointer is null or alive for the call.
    let result = unsafe {
        weavon_convert_with_diagnostics(
            b"a".as_ptr(),
            1,
            c"markdown".as_ptr(),
            c"html".as_ptr(),
            &raw const options,
            ptr::null(),
            0,
            None,
            ptr::null_mut(),
            &raw mut list,
        )
    };
    assert_eq!(take(result).status, WEAVON_ERR_INVALID_ARG);
    assert!(!list.is_null());
    assert_eq!(drain(list), []);
}

#[test]
fn a_null_list_is_empty() {
    // SAFETY: null is permitted.
    unsafe {
        assert_eq!(weavon_diagnostics_count(ptr::null()), 0);
        assert!(weavon_diagnostics_get(ptr::null(), 0).is_null());
        weavon_diagnostics_free(ptr::null_mut());
    }
}

#[test]
fn compat_mode_reports_its_two_stages() {
    let mut options = weavon_convert_options_default();
    options.mode = WEAVON_MODE_COMPAT_PANDOC_3_14;
    let mut watcher = Watcher::new();
    let (taken, _) = run(
        b"*a*\n",
        "markdown",
        "html",
        Some(&options),
        Some(&mut watcher),
    );
    assert_eq!(taken.data, b"<p><em>a</em></p>\n");
    assert_eq!(watcher.stages(), ["read", "write"]);
}

/// C callers of the 0.3.2 header hold these structs by value, so a change of
/// the size or of a field offset breaks them.
#[test]
#[cfg(target_pointer_width = "64")]
fn the_structs_of_0_3_2_keep_their_layout() {
    use std::mem::{offset_of, size_of};
    assert_eq!(size_of::<WeavonResult>(), 32);
    assert_eq!(offset_of!(WeavonResult, data), 8);
    assert_eq!(offset_of!(WeavonResult, len), 16);
    assert_eq!(offset_of!(WeavonResult, error), 24);
    assert_eq!(size_of::<WeavonConvertOptions>(), 64);
    assert_eq!(offset_of!(WeavonConvertOptions, mode), 8);
    assert_eq!(offset_of!(WeavonConvertOptions, main_content), 12);
    assert_eq!(offset_of!(WeavonConvertOptions, clean), 16);
    assert_eq!(offset_of!(WeavonConvertOptions, base_url), 24);
    assert_eq!(offset_of!(WeavonConvertOptions, timeout_ms), 32);
    assert_eq!(offset_of!(WeavonConvertOptions, cancel_token), 40);
    assert_eq!(offset_of!(WeavonConvertOptions, standalone), 48);
    assert_eq!(offset_of!(WeavonConvertOptions, table_of_contents), 49);
    assert_eq!(offset_of!(WeavonConvertOptions, _reserved), 50);
    assert_eq!(offset_of!(WeavonConvertOptions, math_method), 56);
}

#[test]
fn a_zero_filled_options_struct_of_0_3_2_is_enough() {
    // SAFETY: each field of the options permits zero bytes.
    let options: WeavonConvertOptions = unsafe { std::mem::zeroed() };
    // SAFETY: each pointer is null or alive for the call.
    let taken = take(unsafe {
        weavon_convert_ex(
            b"*a*".as_ptr(),
            3,
            c"markdown".as_ptr(),
            c"html".as_ptr(),
            &raw const options,
        )
    });
    assert_eq!(taken.data, b"<p><em>a</em></p>\n");
}

const PROGRAM_C: &str = r##"#include "weavon.h"

#include <stdio.h>
#include <string.h>

struct seen {
    uint64_t next;
    char stages[64];
};

static void on_progress(const WeavonProgressEvent *event, void *user_data) {
    struct seen *seen = user_data;
    if (event->struct_size < sizeof *event || event->sequence != seen->next) {
        seen->next = 1000;
        return;
    }
    seen->next++;
    strcat(seen->stages, event->stage);
    strcat(seen->stages, " ");
}

int main(void) {
    static const char input[] = "See @fig:none.\n";
    struct seen seen = {0, ""};
    WeavonDiagnostics *list = NULL;
    size_t i;
    WeavonResult result = weavon_convert_with_diagnostics(
        (const uint8_t *)input, sizeof input - 1, "markdown+x_crossref", "html", NULL, NULL, 0,
        on_progress, &seen, &list);
    if (result.status != WEAVON_OK || result.error != NULL) {
        return 1;
    }
    printf("%s\n", seen.stages);
    for (i = 0; i < weavon_diagnostics_count(list); i++) {
        const WeavonDiagnostic *item = weavon_diagnostics_get(list, i);
        printf("%d %s %s\n", (int)item->severity, item->code, item->message);
    }
    if (weavon_diagnostics_get(list, i) != NULL) {
        return 2;
    }
    weavon_diagnostics_free(list);
    weavon_diagnostics_free(NULL);
    weavon_result_free(&result);
    return 0;
}
"##;

const CPP_PROGRAM: &str = r##"#include "weavon.h"
static void on_progress(const WeavonProgressEvent *, void *) {}
WeavonProgressCallback callback = on_progress;
int main() { return weavon_diagnostics_count(nullptr) == 0 ? 0 : 1; }
"##;

fn compile(work: &Path, compiler: &str, name: &str, source: &str, standard: &str) -> PathBuf {
    let (source_path, object) = (work.join(name), work.join(format!("{name}.o")));
    std::fs::write(&source_path, source).unwrap();
    let output = Command::new(compiler)
        .args([
            standard,
            "-Wall",
            "-Wextra",
            "-Werror",
            "-pedantic",
            "-c",
            "-I",
        ])
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("include"))
        .arg(&source_path)
        .arg("-o")
        .arg(&object)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{compiler} {standard}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    object
}

#[test]
fn a_strict_c11_program_reads_the_warnings_and_the_stages() {
    let works = |compiler: &str| {
        Command::new(compiler)
            .arg("--version")
            .output()
            .is_ok_and(|output| output.status.success())
    };
    if !works("cc") {
        if cfg!(unix) {
            panic!("cc is not on PATH");
        }
        return;
    }
    let work = Path::new(env!("CARGO_TARGET_TMPDIR")).join("weavon-c-diagnostics");
    std::fs::create_dir_all(&work).unwrap();
    compile(&work, "cc", "c99.c", PROGRAM_C, "-std=c99");
    let object = compile(&work, "cc", "c11.c", PROGRAM_C, "-std=c11");
    if works("c++") {
        compile(&work, "c++", "main.cpp", CPP_PROGRAM, "-std=c++11");
    }
    if cfg!(windows) {
        // I-CABI-01
        return;
    }
    let exe = std::env::current_exe().unwrap();
    let library = exe.ancestors().nth(2).unwrap().join("libweavon_c.a");
    assert!(
        library.is_file(),
        "{} does not exist; build the static library first with `cargo build -p weavon-c`.",
        library.display()
    );
    let program = work.join("program");
    let mut link = Command::new("cc");
    link.arg(&object).arg(&library).arg("-o").arg(&program);
    if cfg!(target_os = "macos") {
        link.args(["-liconv", "-lm"]);
    } else {
        link.args(["-lgcc_s", "-lutil", "-lrt", "-lpthread", "-ldl", "-lm"]);
    }
    let linked = link.output().unwrap();
    assert!(
        linked.status.success(),
        "{}",
        String::from_utf8_lossy(&linked.stderr)
    );
    let run = Command::new(&program).output().unwrap();
    assert!(run.status.success(), "exit {:?}", run.status.code());
    assert_eq!(
        String::from_utf8(run.stdout).unwrap(),
        "read crossref write \n2 W_CROSSREF_UNRESOLVED the cross-reference @fig:none has no target\n"
    );
}
