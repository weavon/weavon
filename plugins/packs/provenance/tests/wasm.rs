//! Tests of the release WebAssembly module in the plugin host of Weavon,
//! `weavon_wasm_filter`, with the restricted limits of a sandboxed run.

mod fixtures;

use provenance::bagit::{BagBuilder, Payload};
use provenance::digest::Algorithm;
use weavon_core::byte_source::SliceSource;
use weavon_core::{Context, PureHost};
use weavon_plugin_kit::testing::{Module, canonical_outline, check_pack, convert, module, run};
use weavon_plugin_sdk::run_on_bytes;
use weavon_wasm_filter::{PluginError, PluginLimits, run_plugin_to_writer_with_context};

use fixtures::tampered::{self, FORGED, Tampered};
use fixtures::{complete_files, damage, trail};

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

/// The status and the output of the module, or the error of the host.
fn status(input: &[u8], limits: &PluginLimits) -> Result<(i32, Vec<u8>), PluginError> {
    let context = Context::new(Box::new(PureHost::sandboxed()));
    let mut output = Vec::new();
    let source = SliceSource(input);
    let bytes = &provenance().bytes;
    match run_plugin_to_writer_with_context(bytes, &source, &mut output, limits, &context) {
        Ok(_) => Ok((0, output)),
        Err(PluginError::PluginReturned(status)) => Ok((status, output)),
        Err(error) => Err(error),
    }
}

#[test]
fn damaged_files_end_with_their_status_in_each_limit() {
    for (name, input, expected) in damage::cases() {
        let native = run_on_bytes(::provenance::run, &input);
        for limits in [PluginLimits::restricted(), PluginLimits::default()] {
            match status(&input, &limits) {
                Ok((status, output)) => {
                    assert_eq!(status, expected, "{name}");
                    assert!(output == native.output, "{name}: the output is different");
                }
                Err(error) => panic!("{name}: {error:?}"),
            }
        }
    }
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
            let result = status(&file, &limits);
            let Ok((0, output)) = result else {
                panic!("{name}: {result:?}");
            };
            let outline = canonical_outline(&output);
            assert!(outline.contains(&row), "{name}: {outline}");
            for text in ["The bag is valid", "have no error", FORGED] {
                assert!(!outline.contains(text), "{name}: {outline}");
            }
        }
    }
}

#[test]
fn changed_files_do_not_stop_the_module() {
    for (name, input) in damage::changed_files(10) {
        match run(provenance(), &input) {
            (Ok(_) | Err(PluginError::PluginReturned(_) | PluginError::OutOfFuel), _) => {}
            (Err(error), _) => panic!("{name}: {error:?}"),
        }
    }
}

#[test]
fn load_files_of_five_hundred_documents_fit_the_restricted_limits() {
    const DOCUMENTS: usize = 500;
    let line = |number: usize| {
        format!(
            "þWVN{number:07}þ\u{14}þWVN{number:07}þ\u{14}þAda Byronþ\u{14}þA short subject lineþ\n"
        )
    };
    let head = "þBEGBATESþ\u{14}þENDBATESþ\u{14}þCUSTODIANþ\u{14}þSUBJECTþ\n";
    let dat = head.to_owned() + &(1..=DOCUMENTS).map(line).collect::<String>();
    assert_eq!(rows(&convert(provenance(), dat.as_bytes())), DOCUMENTS + 1);
    let line =
        |number: usize| format!("WVN{number:07},VOL001,IMAGES\\001\\WVN{number:07}.tif,Y,,,1\n");
    let opt: String = (1..=DOCUMENTS).map(line).collect();
    assert_eq!(rows(&convert(provenance(), opt.as_bytes())), 2 * DOCUMENTS);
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
