#![no_main]

use libfuzzer_sys::fuzz_target;
use weavon_core::{
    CompatMode, Context, ConversionLimits, Reader, ReaderOptions, Sources, default_extensions,
};

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    for (format, mode) in [
        ("fodt", CompatMode::Pandoc3_14),
        ("fods", CompatMode::Native),
        ("fodp", CompatMode::Native),
    ] {
        let Some(Reader::Text(reader)) = weavon_odt::reader(format) else {
            panic!("the {format} reader is missing");
        };
        let mut context = Context::pure().with_compat(mode);
        context.set_conversion_limits(ConversionLimits::restricted());
        let mut options = ReaderOptions::default();
        options.extensions = default_extensions(format);
        let _ = reader.read(&Sources::from_text(text), &options, &mut context);
    }
});
