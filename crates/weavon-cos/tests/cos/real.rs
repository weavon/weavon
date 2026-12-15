use weavon_cos::{CosLimits, CosValue, IncrementalWriter};

use crate::fixture::open;

const PLAIN: &[u8] = include_bytes!("../../../weavon-pdf/fuzz/seeds/pdf_read/page-plain.pdf");
const FLATE: &[u8] = include_bytes!("../../../weavon-pdf/fuzz/seeds/pdf_read/page-flate.pdf");

#[test]
fn each_seed_has_one_page_with_its_text() {
    for seed in [PLAIN, FLATE] {
        let mut document = open(seed);
        assert_eq!(document.page_count().unwrap(), 1);
        let page = document.page(0).unwrap();
        assert_eq!(page.media_box, Some([0.0, 0.0, 612.0, 792.0]));
        let fonts = page.resources.unwrap();
        assert!(fonts.contains_key(&b"Font"[..]));
        let CosValue::Stream(stream) = document.get_object(page.contents[0]).unwrap() else {
            panic!("not a stream");
        };
        let text = document.decode_stream(&stream).unwrap();
        assert!(text.windows(13).any(|window| window == b"(Hello world)"));
    }
}

#[test]
fn each_seed_takes_an_incremental_edit() {
    for seed in [PLAIN, FLATE] {
        let mut writer = IncrementalWriter::open(seed, None, CosLimits::default()).unwrap();
        let info = writer.alloc_id().unwrap();
        let title = [(b"Title".to_vec(), CosValue::String(b"Seed".to_vec()))];
        writer
            .set_object(info, CosValue::Dict(title.into_iter().collect()))
            .unwrap();
        writer
            .set_trailer_entry(b"Info".to_vec(), CosValue::Ref(info))
            .unwrap();
        let output = writer.finish_and_verify().unwrap();
        assert_eq!(&output.bytes[..seed.len()], seed);
        assert_eq!(open(&output.bytes).page_count().unwrap(), 1);
    }
}
