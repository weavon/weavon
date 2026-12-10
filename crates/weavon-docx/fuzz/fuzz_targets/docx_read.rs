#![no_main]

use libfuzzer_sys::fuzz_target;
use weavon_core::{Context, Limits, Reader, ReaderOptions, default_extensions};

fuzz_target!(|data: &[u8]| {
    let Some(Reader::Binary(reader)) = weavon_docx::reader("docx") else {
        panic!("the docx reader is missing");
    };
    let mut context = Context::pure();
    context.limits = Limits {
        max_archive_size: 16 << 20,
        ..Limits::restricted()
    };
    let mut options = ReaderOptions::default();
    options.extensions = default_extensions("docx");
    let _ = reader.read(data, &options, &mut context);
});
