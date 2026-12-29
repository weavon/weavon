use weavon_core::byte_source::SliceSource;
use weavon_cos::read::{PackedFault, PackedIndex};
use weavon_cos::{
    CosDoc, CosError, CosLimits, Indirect, Limit, ObjRef, Object, ParsePolicy, PdfString,
};

use crate::common::{CATALOG, PAGES, Pdf, no_repair};

fn object_stream_file(first: usize, data: &str, objects: &[u32]) -> Vec<u8> {
    let mut pdf = Pdf::new();
    pdf.object(1, CATALOG).object(2, PAGES);
    for (index, &num) in objects.iter().enumerate() {
        pdf.compressed(num, 10, index as u16);
    }
    pdf.raw_object_stream(10, objects.len(), first, data);
    pdf.xref_stream(11, "/Root 1 0 R", false);
    pdf.bytes
}

fn get(bytes: &[u8], num: u32) -> Result<Indirect, CosError> {
    let source = SliceSource(bytes);
    let doc = CosDoc::open(&source, no_repair())?;
    doc.get_object(ObjRef::new(num, 0))
}

#[test]
fn each_object_of_an_object_stream_reads_from_its_own_bytes() {
    let bytes = object_stream_file(8, "3 0 4 7 (three) 44", &[3, 4]);
    assert_eq!(
        get(&bytes, 3).unwrap(),
        Indirect::Object(Object::String(PdfString::literal(b"three".to_vec())))
    );
    assert_eq!(get(&bytes, 4).unwrap(), Indirect::Object(Object::Int(44)));
}

#[test]
fn a_damaged_object_stream_header_is_malformed() {
    let cases: [(&str, usize, &str, &[u32], u32); 5] = [
        (
            "the entry names another object",
            8,
            "3 0 4 7 (three) 44",
            &[4, 3],
            4,
        ),
        (
            "an object runs into the next one",
            8,
            "3 0 4 5 [1 2 3]",
            &[3, 4],
            3,
        ),
        (
            "an object leaves bytes to the next one",
            8,
            "3 0 4 5 [1 2 3]",
            &[3, 4],
            4,
        ),
        (
            "/First points into the header",
            0,
            "3 0 4 7 (three) 44",
            &[3, 4],
            3,
        ),
        ("the offsets go down", 8, "3 3 4 0 44 (three)", &[3, 4], 3),
    ];
    for (case, first, data, objects, num) in cases {
        let bytes = object_stream_file(first, data, objects);
        let error = get(&bytes, num).unwrap_err();
        assert!(
            matches!(error, CosError::Malformed { .. }),
            "{case} gave {error:?}"
        );
    }
}

#[test]
fn the_repair_policy_gives_the_bytes_of_each_compressed_object() {
    let bytes = |doc: &CosDoc<'_>, num| {
        let bytes = doc.compressed_bytes(num).unwrap().unwrap();
        String::from_utf8(bytes.as_ref().to_vec()).unwrap()
    };
    let repair = || CosLimits {
        policy: ParsePolicy::Repair,
        ..no_repair()
    };
    let source = SliceSource(object_stream_file(8, "3 3 4 0 44 (three)", &[3, 4]));
    let doc = CosDoc::open(&source, repair()).unwrap();
    assert_eq!(bytes(&doc, 3), "(three)");
    assert_eq!(bytes(&doc, 4), "44 (three)");
    assert!(doc.compressed_bytes(1).unwrap().is_none());

    let source = SliceSource(object_stream_file(8, "3 0 4 x (three)", &[3, 4]));
    let doc = CosDoc::open(&source, repair()).unwrap();
    assert_eq!(bytes(&doc, 3), "(three)");
    assert!(doc.compressed_bytes(4).is_err());
}

#[test]
fn the_decoded_length_counts_each_decoded_stream_one_time() {
    let mut pdf = Pdf::with_catalog();
    pdf.object_stream(5, &[(3, "(three)"), (4, "44")]);
    pdf.xref_stream(6, "/Root 1 0 R", false);
    let source = SliceSource(pdf.bytes);
    let doc = CosDoc::open(&source, no_repair()).unwrap();
    let rows = 7 * 7;
    assert_eq!(doc.decoded_len(), rows);
    doc.get_object(ObjRef::new(3, 0)).unwrap();
    doc.get_object(ObjRef::new(4, 0)).unwrap();
    let object_stream = "3 0 4 8 (three) 44 ".len() as u64;
    assert_eq!(doc.decoded_len(), rows + object_stream);
}

#[test]
fn only_the_repair_policy_counts_a_stream_without_a_filter() {
    let data = "3 0 4 7 (three) 44";
    let source = SliceSource(object_stream_file(8, data, &[3, 4]));
    let read = |policy| {
        let limits = CosLimits {
            policy,
            ..no_repair()
        };
        let doc = CosDoc::open(&source, limits).unwrap();
        let before = doc.decoded_len();
        for num in [3, 4] {
            doc.get_object(ObjRef::new(num, 0)).unwrap();
        }
        doc.decoded_len() - before
    };
    assert_eq!(read(ParsePolicy::Strict), 0);
    assert_eq!(read(ParsePolicy::Repair), data.len() as u64);
}

#[test]
fn the_total_limit_covers_the_cross_reference_streams_and_each_other_stream() {
    let mut pdf = Pdf::with_catalog();
    pdf.object_stream(5, &[(3, "(three)"), (4, "44")]);
    pdf.xref_stream(6, "/Root 1 0 R", false);
    let source = SliceSource(pdf.bytes);
    let rows = 7 * 7;
    let object_stream = "3 0 4 8 (three) 44 ".len() as u64;
    let open = |max_total_decoded_len, policy| {
        let limits = CosLimits {
            max_total_decoded_len,
            policy,
            ..no_repair()
        };
        CosDoc::open(&source, limits)
    };
    for policy in [ParsePolicy::Strict, ParsePolicy::Repair] {
        let doc = open(rows + object_stream, policy).unwrap();
        doc.get_object(ObjRef::new(3, 0)).unwrap();
        assert_eq!(doc.decoded_len(), rows + object_stream);

        let doc = open(rows + object_stream - 1, policy).unwrap();
        for _ in 0..2 {
            let result = doc.get_object(ObjRef::new(3, 0));
            assert!(
                matches!(result, Err(CosError::Limit(Limit::TotalDecodedLen))),
                "{policy:?} gave {result:?}"
            );
            assert_eq!(doc.decoded_len(), rows);
        }
        let short = open(rows - 1, policy);
        assert!(
            matches!(short, Err(CosError::Limit(Limit::TotalDecodedLen))),
            "{policy:?} gave {short:?}"
        );
    }
}

#[test]
fn a_repaired_index_keeps_the_good_prefix_and_charges_both_tables() {
    let data = b"8 3 8 0 7 99 6 bad    42 7";
    let index = PackedIndex::read(data, 22, 4, 4).unwrap();
    assert_eq!(index.numbers().collect::<Vec<_>>(), [8, 8, 7]);
    assert_eq!(index.start(8, 1), Some(22));
    assert_eq!(index.start(8, 2), Some(25));
    assert_eq!(index.start(7, 0), Some(121));
    assert_eq!(index.start(6, 3), None);
    assert_eq!(index.storage_bytes(), 48);
    assert!(matches!(
        PackedIndex::read(data, 22, 4, 3),
        Err(PackedFault::TooMany)
    ));
    assert!(matches!(
        PackedIndex::read(data, data.len() + 1, 1, 3),
        Err(PackedFault::Header)
    ));
    assert!(matches!(
        PackedIndex::read(data, 0, data.len(), 3),
        Err(PackedFault::Header)
    ));
}
