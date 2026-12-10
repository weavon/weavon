#![no_main]

use libfuzzer_sys::fuzz_target;
use weavon_core::{Context, Limits, Reader, ReaderOptions, default_extensions};

fuzz_target!(|data: &[u8]| {
    let Some(Reader::Binary(reader)) = weavon_office::reader("pptx") else {
        panic!("the pptx reader is missing");
    };
    let mut context = Context::pure();
    context.limits = Limits {
        max_archive_size: 16 << 20,
        ..Limits::restricted()
    };
    let mut options = ReaderOptions::default();
    options.extensions = default_extensions("pptx");
    let _ = reader.read(data, &options, &mut context);
});
