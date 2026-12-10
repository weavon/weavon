#![no_main]

use libfuzzer_sys::fuzz_target;
use weavon_core::{Context, Limits, Reader, ReaderOptions, Sources, default_extensions};

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let Some(Reader::Text(reader)) = weavon_odt::reader("fodt") else {
        panic!("the fodt reader is missing");
    };
    let mut context = Context::pure();
    context.limits = Limits::restricted();
    let mut options = ReaderOptions::default();
    options.extensions = default_extensions("fodt");
    let _ = reader.read(&Sources::from_text(text), &options, &mut context);
});
