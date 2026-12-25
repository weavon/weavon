//! Tests of the release WebAssembly module in the plugin host of Weavon,
//! `weavon_wasm_filter`.

mod fixtures;

use provenance::bagit::{BagBuilder, Payload};
use provenance::digest::Algorithm;
use weavon_core::byte_source::ByteSource;
use weavon_core::{Context, PureHost};
use weavon_plugin_kit::testing::{
    Module, canonical_outline, check_low_fuel, check_no_host_error, check_pack, check_statuses,
    convert, module, returned, run, status, usual_limits,
};
use weavon_plugin_sdk::{Failure, run_on_bytes};
use weavon_wasm_filter::{PluginError, PluginLimits, run_plugin_to_writer_with_context};

use fixtures::archive::{FILE, PAX, gzip, pax, tar, tar_entry};
use fixtures::tampered::{self, FORGED, Tampered, bag_tar, borrowed};
use fixtures::{complete_files, damage, entities, long, namespaces, trail};

const LIMIT: i32 = Failure::Limit.status();

fn provenance() -> &'static Module {
    module("weavon-plugin-provenance")
}

fn rows(outline: &str) -> usize {
    outline
        .lines()
        .filter(|line| line.starts_with("td: "))
        .count()
}

#[test]
fn pack_names_one_module_for_each_format() {
    let descriptor = include_bytes!("../plugin.json");
    let formats = [
        "concordance",
        "opticon",
        "edrm",
        "bagit",
        "premis",
        "mets",
        "c2pa",
        "audit-trail",
    ];
    check_pack("provenance", descriptor, provenance(), &formats);
    assert_eq!(provenance().file_name, "provenance.wasm");
}

#[test]
fn module_gives_the_output_of_the_native_reader() {
    for (name, file) in complete_files() {
        let native = run_on_bytes(::provenance::run, &file);
        assert_eq!(native.status, 0, "{name}");
        let (result, output) = run(provenance(), &file);
        assert!(result.is_ok(), "{name}: {result:?}");
        assert_eq!(
            canonical_outline(&output),
            canonical_outline(&native.output),
            "{name}"
        );
    }
}

#[test]
fn damaged_files_end_with_their_status_in_each_limit() {
    check_statuses(provenance(), ::provenance::run, &damage::cases());
}

#[test]
fn tampered_files_have_a_finding_and_no_good_result_in_each_limit() {
    for Tampered {
        name,
        file,
        finding,
    } in tampered::cases()
    {
        let row = format!("td: {finding}\n");
        for limits in [PluginLimits::restricted(), PluginLimits::default()] {
            let (status, output) = status(provenance(), &file, &limits);
            assert_eq!(status, 0, "{name}");
            let outline = canonical_outline(&output);
            assert!(outline.contains(&row), "{name}: {outline}");
            for text in ["The bag is valid", "have no error", FORGED] {
                assert!(!outline.contains(text), "{name}: {outline}");
            }
        }
    }
}

struct LargeTar {
    start: Vec<u8>,
    len: u64,
}

impl ByteSource for LargeTar {
    fn len(&self) -> u64 {
        self.len
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<usize> {
        let len = usize::try_from(self.len.saturating_sub(offset))
            .map_or(buf.len(), |left| left.min(buf.len()));
        for (at, byte) in (offset..).zip(&mut buf[..len]) {
            let at = usize::try_from(at).ok();
            *byte = at.and_then(|at| self.start.get(at)).copied().unwrap_or(0);
        }
        Ok(len)
    }
}

#[test]
fn file_too_large_for_a_tar_header_has_its_size_in_a_pax_record() {
    const LARGE: usize = 1 << 33;
    const FINDING: &str = "Error | data/b.txt | The entry has two different sizes.";
    let outline = |size: usize, in_header: usize| {
        let record = pax(PAX, &format!("size={size}"));
        let entry = tar_entry(FILE, "bag/data/b.txt", in_header, b"");
        let mut start = bag_tar(&[record, entry]);
        start.truncate(start.len() - 1_024);
        let len = start.len() + size.next_multiple_of(512) + 1_024;
        let source = LargeTar {
            start,
            len: len as u64,
        };
        let context = Context::new(Box::new(PureHost::sandboxed()));
        let mut output = Vec::new();
        let limits = PluginLimits::restricted();
        let bytes = &provenance().bytes;
        let result =
            run_plugin_to_writer_with_context(bytes, &source, &mut output, &limits, &context);
        assert!(result.is_ok(), "{size}: {result:?}");
        canonical_outline(&output)
    };
    for in_header in [0, LARGE - 1] {
        let outline = outline(LARGE, in_header);
        assert!(outline.contains("| 8589934592 |"), "{outline}");
        assert!(!outline.contains(FINDING), "{outline}");
    }
    for (size, in_header) in [(LARGE, 4), (LARGE - 1, 0)] {
        let outline = outline(size, in_header);
        assert!(outline.contains(FINDING), "{outline}");
    }
}

#[test]
fn changed_files_do_not_stop_the_module() {
    for (name, input) in damage::changed_files(10) {
        match run(provenance(), &input) {
            (Ok(_) | Err(PluginError::PluginReturned(_)), _) => {}
            (Err(error), _) => panic!("{name}: {error:?}"),
        }
    }
}

fn concordance(documents: usize) -> String {
    let line = |number: usize| {
        format!(
            "þWVN{number:07}þ\u{14}þWVN{number:07}þ\u{14}þAda Byronþ\u{14}þA short subject lineþ\n"
        )
    };
    let head = "þBEGBATESþ\u{14}þENDBATESþ\u{14}þCUSTODIANþ\u{14}þSUBJECTþ\n";
    head.to_owned() + &(1..=documents).map(line).collect::<String>()
}

#[test]
fn load_files_of_five_hundred_documents_fit_the_restricted_limits() {
    const DOCUMENTS: usize = 500;
    let dat = concordance(DOCUMENTS);
    assert_eq!(rows(&convert(provenance(), dat.as_bytes())), DOCUMENTS + 1);
    let line =
        |number: usize| format!("WVN{number:07},VOL001,IMAGES\\001\\WVN{number:07}.tif,Y,,,1\n");
    let opt: String = (1..=DOCUMENTS).map(line).collect();
    assert_eq!(rows(&convert(provenance(), opt.as_bytes())), 2 * DOCUMENTS);
}

#[test]
fn load_file_of_ten_thousand_documents_fits_only_the_usual_limits() {
    const DOCUMENTS: usize = 10_000;
    let dat = concordance(DOCUMENTS);
    let (usual, output) = status(provenance(), dat.as_bytes(), &usual_limits());
    assert_eq!(usual, 0);
    assert_eq!(rows(&canonical_outline(&output)), DOCUMENTS + 1);
    assert_eq!(returned(provenance(), dat.as_bytes()), LIMIT);
}

#[test]
fn bag_of_one_megabyte_has_all_its_digest_checks_with_the_usual_limits() {
    let text = |file: usize| {
        let lines =
            (0..2_500).map(|line| format!("File {file} has the line with number {line}.\n"));
        lines.collect::<String>()
    };
    let texts: Vec<_> = (0..10)
        .map(|file| (format!("text-{file}.txt"), text(file)))
        .collect();
    let payload = texts.iter().map(|(path, text)| Payload {
        path,
        bytes: text.as_bytes(),
    });
    let bag = BagBuilder {
        name: "bag",
        info: Vec::new(),
        algorithms: vec![Algorithm::Sha256],
        payload: payload.collect(),
    };
    let files = bag.files().expect("the bag builds");
    let paths = files.keys().map(|path| format!("bag/{path}"));
    let files: Vec<_> = paths.zip(files.values().cloned()).collect();
    let bag = gzip(&tar(&borrowed(&files), &[]));
    let outline = |limits| {
        let (status, output) = status(provenance(), &bag, &limits);
        assert_eq!(status, 0);
        canonical_outline(&output)
    };
    let usual = outline(usual_limits());
    assert!(usual.contains("para: The bag is valid."), "{usual}");
    let restricted = outline(PluginLimits::restricted());
    let text = "The bag has no error, and the plugin did not check each digest.";
    assert!(restricted.contains(text), "{restricted}");
}

#[test]
fn files_with_much_work_and_little_output_end_with_a_status_in_a_restricted_run() {
    let elements = "<x y=\"1\">text</x>".repeat(400_000 / 18);
    let unknown = |root: &str| format!("<{root}><Batch/>{elements}</{root}>").into_bytes();
    let unlisted = (0..2_000).map(|file| {
        let path = format!("bag/data/file-{file}.txt");
        tar_entry(FILE, &path, 1, b"x")
    });
    let files = [
        ("EDRM", unknown("Root")),
        ("PREMIS", unknown("premis")),
        ("METS", unknown("mets")),
        ("a bag", bag_tar(&unlisted.collect::<Vec<_>>())),
    ];
    for (name, file) in files {
        assert_eq!(returned(provenance(), &file), LIMIT, "{name}");
    }
}

#[test]
fn files_with_one_long_part_end_with_a_status_in_each_limit() {
    check_no_host_error(provenance(), &long::cases());
}

#[test]
fn files_with_many_namespaces_end_with_a_status_in_each_limit() {
    check_no_host_error(provenance(), &namespaces::cases());
}

#[test]
fn files_with_many_uris_for_one_prefix_end_with_a_status_in_each_limit() {
    check_no_host_error(provenance(), &namespaces::reused_prefix());
}

#[test]
fn files_with_many_attributes_that_have_a_prefix_end_with_a_status_in_each_limit() {
    check_no_host_error(provenance(), &namespaces::attributes());
}

#[test]
fn file_with_small_entities_fits_the_restricted_limits() {
    let outline = convert(provenance(), &namespaces::small_entities());
    let events = outline.lines().filter(|&line| line == "td: fixity check");
    assert_eq!(events.count(), 11, "{outline}");
}

#[test]
fn files_with_many_references_to_entities_end_with_a_status_in_each_limit() {
    check_no_host_error(provenance(), &entities::references());
}

#[test]
fn file_with_a_long_document_type_has_no_format_in_each_limit() {
    let file = entities::nested_references(5_000, 350);
    for limits in [
        PluginLimits::restricted(),
        PluginLimits::default(),
        usual_limits(),
    ] {
        let (status, _) = status(provenance(), &file, &limits);
        assert_eq!(status, Failure::UnknownFormat.status());
    }
}

#[test]
fn premis_files_with_many_equal_elements_end_with_a_status_in_each_limit() {
    check_no_host_error(provenance(), &entities::premis_streams());
}

#[test]
fn mets_and_edrm_files_with_many_equal_elements_end_with_a_status_in_each_limit() {
    check_no_host_error(provenance(), &entities::mets_and_edrm_streams());
}

#[test]
fn files_with_many_expensive_parts_end_with_a_status_in_each_limit() {
    check_no_host_error(provenance(), &entities::expensive_parts());
}

#[test]
fn file_with_many_references_or_elements_from_entities_has_its_events() {
    let events = |file: &[u8], limits: &PluginLimits| {
        let (status, output) = status(provenance(), file, limits);
        assert_eq!(status, 0);
        let outline = canonical_outline(&output);
        assert!(outline.contains("fixity check"), "{outline}");
        outline
    };
    events(
        &entities::nested_references(20, 2),
        &PluginLimits::restricted(),
    );
    events(&entities::nested_references(500, 20), &usual_limits());
    let outline = events(&entities::events(3_000), &usual_limits());
    assert!(outline.contains("3001 errors"), "{outline}");
}

#[test]
fn files_end_with_a_status_in_a_host_with_little_fuel() {
    let files = complete_files().into_iter();
    let mut files: Vec<_> = files.map(|(name, file)| (name.to_owned(), file)).collect();
    files.extend(long::cases());
    let text = " \n".repeat(4 << 20);
    let mut archive = gzip(text.as_bytes());
    files.push(("a gzip file".into(), archive.clone()));
    archive.splice(3..4, [1 << 4]);
    let comment = b" ".repeat(4 << 20);
    archive.splice(10..10, [&comment[..], &[0]].concat());
    files.push(("a gzip file with a long comment".into(), archive));
    check_low_fuel(provenance(), &files);
}

/// The digests must leave sufficient fuel for the output.
#[test]
fn bag_and_trail_with_many_digests_fit_the_restricted_limits() {
    let paths: Vec<String> = (0..300)
        .map(|number| format!("file-{number}.txt"))
        .collect();
    let payload = paths.iter().map(|path| Payload {
        path,
        bytes: &[7; 400],
    });
    let bag = BagBuilder {
        name: "bag",
        info: Vec::new(),
        algorithms: vec![Algorithm::Sha512],
        payload: payload.collect(),
    };
    let outline = convert(provenance(), &bag.zip().expect("the bag builds"));
    assert!(outline.contains("the plugin did not check each digest"));
    assert!(outline.matches("SHA-512 matches").count() > 30);
    let outline = convert(provenance(), trail(500).as_bytes());
    let text = "The trail is above the limit of one run.";
    assert!(outline.contains(text), "{outline}");
}

#[test]
fn file_of_one_hundred_and_fifty_kilobytes_gets_its_digest_check() {
    let bytes = vec![7; 150_000];
    let bag = BagBuilder {
        name: "bag",
        info: Vec::new(),
        algorithms: vec![Algorithm::Sha512],
        payload: vec![Payload {
            path: "a.bin",
            bytes: &bytes,
        }],
    };
    let outline = convert(provenance(), &bag.zip().expect("the bag builds"));
    assert!(outline.contains("para: The bag is valid."), "{outline}");
}
