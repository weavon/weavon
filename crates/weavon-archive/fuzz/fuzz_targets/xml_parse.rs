#![no_main]

use libfuzzer_sys::fuzz_target;
use weavon_archive::opc::parse_relationships;
use weavon_archive::xml::{XmlLimits, XmlOptions, parse};
use weavon_core::Limits;

fuzz_target!(|data: &[u8]| {
    let Some((&option_byte, rest)) = data.split_first() else {
        return;
    };
    let Ok(text) = std::str::from_utf8(rest) else {
        return;
    };
    let options = XmlOptions {
        html_entities: option_byte & 1 == 1,
        ..XmlOptions::default()
    };
    let limits = XmlLimits::from_limits(&Limits::restricted());
    if let Ok(doc) = parse(text, &limits, options) {
        let _ = parse_relationships(&doc);
    }
});
