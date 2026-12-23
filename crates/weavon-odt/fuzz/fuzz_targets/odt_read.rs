#![no_main]

use libfuzzer_sys::fuzz_target;
use weavon_core::{
    CompatMode, Context, ConversionLimits, Limits, Reader, ReaderOptions, default_extensions,
};

fuzz_target!(|data: &[u8]| {
    for (format, mode) in [
        ("odt", CompatMode::Pandoc3_14),
        ("ods", CompatMode::Native),
        ("odp", CompatMode::Native),
    ] {
        let Some(Reader::Binary(reader)) = weavon_odt::reader(format) else {
            panic!("the {format} reader is missing");
        };
        let mut context = Context::pure().with_compat(mode);
        context.set_conversion_limits(ConversionLimits::new(Limits {
            max_archive_size: 16 << 20,
            ..Limits::restricted()
        }));
        let mut options = ReaderOptions::default();
        options.extensions = default_extensions(format);
        let _ = reader.read(data, &options, &mut context);
    }
});
