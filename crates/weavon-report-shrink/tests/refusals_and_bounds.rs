//! Refusal, budget, and publication boundary tests for `weavon-report-shrink`.

#![allow(
    clippy::unwrap_used,
    reason = "refusal and bound tests assert on concrete fixtures"
)]

mod support;

use support::{BaseCodec, read_zip};
use weavon_base::json::{JsonKind, JsonValue};
use weavon_report_shrink::{
    FaultPredicate::{Clean, Inconclusive, Reproduced},
    Format::*,
    InvocationContext::*,
    ShrinkError::*,
    *,
};

const PIN: Signature = Signature {
    target: Plain,
    code: FaultCode::Parse,
    stage: Stage::Read,
    class: 7,
    site: 42,
};
struct Judge<F> {
    judge: F,
    calls: usize,
    deadline: usize,
}
impl<F: FnMut(usize, &[u8]) -> FaultPredicate> FaultOracle for Judge<F> {
    fn run(&mut self, bytes: &[u8]) -> FaultPredicate {
        self.calls += 1;
        (self.judge)(self.calls, bytes)
    }
    fn expired(&mut self) -> bool {
        self.calls >= self.deadline
    }
}
fn judge<F: FnMut(usize, &[u8]) -> FaultPredicate>(judge: F) -> Judge<F> {
    Judge {
        judge,
        calls: 0,
        deadline: usize::MAX,
    }
}
#[derive(Default)]
struct Scan {
    result: Redactions,
    seen: Vec<String>,
}
impl RedactVerifier for Scan {
    fn scan(&mut self, text: &str) -> Result<Redactions, ShrinkError> {
        self.seen.push(text.into());
        Ok(self.result)
    }
}

fn fuel() -> Fuel {
    Fuel::new(512 << 20, usize::MAX, 64)
}
fn refused(result: Result<VerifiedBundle, ShrinkError>, err: ShrinkError, code: &str) {
    let mut output = Vec::new();
    let failure = result
        .map(|archive| output.extend_from_slice(archive.bytes()))
        .unwrap_err();
    assert_eq!(failure, err);
    assert_eq!(failure.code(), code);
    assert_eq!(failure.exit_code(), 4);
    assert!(output.is_empty());
}

#[test]
fn mcp_has_no_access_to_the_input_or_ports() {
    for route in [McpDirect, McpNested] {
        let mut reads = 0;
        let mut oracle = judge(|_, _| Clean);
        let mut scan = Scan::default();
        let result = shrink(
            route,
            Plain,
            || {
                reads += 1;
                Ok(b"private")
            },
            0,
            &mut fuel(),
            &mut BaseCodec::default(),
            &mut oracle,
            &mut scan,
        );
        refused(result, LocalOnly, "E_LOCAL_ONLY");
        assert_eq!((reads, oracle.calls, scan.seen.len()), (0, 0, 0));
    }
}

#[test]
fn pin_rejects_other_sites_classes_stages_and_clean_results() {
    for other in [
        Clean,
        Inconclusive,
        Reproduced(Signature { class: 8, ..PIN }),
        Reproduced(Signature { site: 43, ..PIN }),
        Reproduced(Signature {
            stage: Stage::Write,
            ..PIN
        }),
        Reproduced(Signature {
            target: Html,
            ..PIN
        }),
    ] {
        let mut oracle = judge(|n, _| if n == 3 { other } else { Reproduced(PIN) });
        refused(
            shrink(
                LocalCli,
                Plain,
                || Ok(b"secret"),
                MAX_TRIALS,
                &mut fuel(),
                &mut BaseCodec::default(),
                &mut oracle,
                &mut Scan::default(),
            ),
            NotReproducible,
            "E_REPORT_NOT_REPRODUCIBLE",
        );
        assert_eq!(oracle.calls, 3);
    }
}

#[test]
fn no_private_cut_or_alternative_fault() {
    let input = b"# Quincefield\n\n**Amberlight**\n\n- Whitemoor";
    for lost in [Clean, Reproduced(Signature { site: 93, ..PIN })] {
        let mut oracle = judge(|n, b| {
            if n <= 3 {
                assert_eq!(b, input);
                return Reproduced(PIN);
            }
            assert_eq!(n, 4);
            let text = std::str::from_utf8(b).unwrap();
            assert!(text.contains("# w") && text.contains("**w**") && text.contains("- w"));
            assert!(
                !text.contains("Quincefield")
                    && !text.contains("Amberlight")
                    && !text.contains("Whitemoor")
            );
            lost
        });
        refused(
            shrink(
                LocalCli,
                Markdown,
                || Ok(input),
                MAX_TRIALS,
                &mut fuel(),
                &mut BaseCodec::default(),
                &mut oracle,
                &mut Scan::default(),
            ),
            NeedsPrivateText,
            "E_REPORT_NEEDS_PRIVATE_TEXT",
        );
        assert_eq!(oracle.calls, 4);
    }
}

#[test]
fn independent_scan_stops_on_token_or_count_and_checks_joined_runs() {
    for result in [
        Redactions {
            count: 1,
            matched_tokens: 0,
        },
        Redactions {
            count: 0,
            matched_tokens: 1,
        },
    ] {
        let mut scan = Scan {
            result,
            ..Default::default()
        };
        let mut oracle = judge(|_, _| Reproduced(PIN));
        refused(
            shrink(
                LocalCli,
                Json,
                || Ok(br#""Quincefield""#),
                MAX_TRIALS,
                &mut fuel(),
                &mut BaseCodec::default(),
                &mut oracle,
                &mut scan,
            ),
            Unsafe,
            "E_REPORT_UNSAFE",
        );
        assert_eq!(scan.seen, ["w"]);
        assert_eq!(oracle.calls, 4);
    }
    struct Joined;
    impl RedactVerifier for Joined {
        fn scan(&mut self, s: &str) -> Result<Redactions, ShrinkError> {
            Ok(Redactions {
                matched_tokens: usize::from(s == "ww"),
                count: 0,
            })
        }
    }
    let mut oracle = judge(|_, bytes| {
        if bytes.contains(&b',') {
            Reproduced(PIN)
        } else {
            Clean
        }
    });
    refused(
        shrink(
            LocalCli,
            Json,
            || Ok(br#"["Quincefield","Whitemoor"]"#),
            MAX_TRIALS,
            &mut fuel(),
            &mut BaseCodec::default(),
            &mut oracle,
            &mut Joined,
        ),
        Unsafe,
        "E_REPORT_UNSAFE",
    );
}

#[test]
fn harmless_manifest_words_in_source_are_scrubbed_without_false_refusal() {
    for input in [
        "case.txt",
        "report.json",
        "privacy_verified",
        "E_PARSE",
        "synthetic",
    ] {
        let mut oracle = judge(|_, b| {
            if b == input.as_bytes() || b.contains(&b'w') {
                Reproduced(PIN)
            } else {
                Clean
            }
        });
        let bundle = shrink(
            LocalCli,
            Plain,
            || Ok(input),
            MAX_TRIALS,
            &mut fuel(),
            &mut BaseCodec::default(),
            &mut oracle,
            &mut Scan::default(),
        )
        .unwrap();
        let entries = read_zip(bundle.bytes()).unwrap();
        assert_eq!(entries[0].1, b"w\n\n");
    }
}

#[test]
fn prose_lengths_spacing_and_word_counts_cannot_change_a_report() {
    let mut prior = None;
    for n in 1..=1000 {
        let name = format!("{}  \t {}", "X".repeat(n), "N ".repeat(n % 7));
        let mut oracle = judge(|run, b| {
            if run == 4 {
                assert_eq!(b, b"w\n\n");
            }
            if run <= 3 || b.contains(&b'w') {
                Reproduced(PIN)
            } else {
                Clean
            }
        });
        let report = shrink(
            LocalCli,
            Plain,
            || Ok(name),
            MAX_TRIALS,
            &mut fuel(),
            &mut BaseCodec::default(),
            &mut oracle,
            &mut Scan::default(),
        )
        .unwrap();
        if let Some(prior) = &prior {
            assert_eq!(report.bytes(), prior);
        }
        prior = Some(report.into_bytes());
    }
}

#[test]
fn deadline_child_failure_depth_steps_and_memory_fail_closed() {
    for mut f in [
        Fuel::new(1, 1000000, 10),
        Fuel::new(1 << 20, 5, 10),
        Fuel::new(1 << 20, 1000000, 2),
    ] {
        refused(
            shrink(
                LocalCli,
                Json,
                || Ok("[[[0]]]"),
                MAX_TRIALS,
                &mut f,
                &mut BaseCodec::default(),
                &mut judge(|_, _| Reproduced(PIN)),
                &mut Scan::default(),
            ),
            Limit,
            "E_REPORT_LIMIT",
        );
    }
    let mut oracle = judge(|_, _| Reproduced(PIN));
    oracle.deadline = 7;
    refused(
        shrink(
            LocalCli,
            Json,
            || Ok("56789"),
            MAX_TRIALS,
            &mut fuel(),
            &mut BaseCodec::default(),
            &mut oracle,
            &mut Scan::default(),
        ),
        Limit,
        "E_REPORT_LIMIT",
    );
    refused(
        shrink(
            LocalCli,
            Plain,
            || Ok("test"),
            MAX_TRIALS,
            &mut fuel(),
            &mut BaseCodec::default(),
            &mut judge(|_, _| FaultPredicate::Limit),
            &mut Scan::default(),
        ),
        Limit,
        "E_REPORT_LIMIT",
    );
}

#[test]
fn trial_ceiling_is_hard_even_when_caller_allows_more() {
    let input = format!(
        "[{}]",
        (0..1500)
            .map(|i| match (i * 73 % 127) % 3 {
                0 => "null",
                1 => "true",
                _ => "123456",
            })
            .collect::<Vec<_>>()
            .join(",")
    );
    for cap in [8, MAX_TRIALS, usize::MAX] {
        let mut oracle = judge(|n, _| if n <= 4 { Reproduced(PIN) } else { Clean });
        refused(
            shrink(
                LocalCli,
                Json,
                || Ok(&input),
                cap,
                &mut fuel(),
                &mut BaseCodec::default(),
                &mut oracle,
                &mut Scan::default(),
            ),
            Limit,
            "E_REPORT_LIMIT",
        );
        assert_eq!(oracle.calls, cap.min(2048));
    }
}

#[test]
fn final_three_replays_are_mandatory() {
    for drift in 5..=7 {
        let mut oracle = judge(|n, b| {
            if n > 3 {
                assert_eq!(b, b"0");
            }
            if n == drift { Clean } else { Reproduced(PIN) }
        });
        refused(
            shrink(
                LocalCli,
                Json,
                || Ok("123456"),
                2048,
                &mut fuel(),
                &mut BaseCodec::default(),
                &mut oracle,
                &mut Scan::default(),
            ),
            NotReproducible,
            "E_REPORT_NOT_REPRODUCIBLE",
        );
        assert_eq!(oracle.calls, drift);
    }
}

#[test]
fn bad_containers_or_broken_html_never_reach_an_oracle_cut() {
    for (format, broken) in [
        (Docx, "PK"),
        (Pptx, "unknown"),
        (Xlsx, "bad zip"),
        (Pdf, "%PDF-1.5\n%%EOF"),
        (Html, "<table></tr>"),
    ] {
        let mut oracle = judge(|_, _| Reproduced(PIN));
        refused(
            shrink(
                LocalCli,
                format,
                || Ok(broken),
                2048,
                &mut fuel(),
                &mut BaseCodec::default(),
                &mut oracle,
                &mut Scan::default(),
            ),
            Unsafe,
            "E_REPORT_UNSAFE",
        );
        assert_eq!(oracle.calls, 3);
    }
}

#[test]
fn malformed_text_inputs_rebuild_structurally_without_leaks() {
    for (format, broken) in [
        (Json, "[{]"),
        (Latex, r"\begin{table}\end{figure}"),
        (Csv, "\"incomplete"),
    ] {
        let mut oracle = judge(|_, _| Reproduced(PIN));
        let bundle = shrink(
            LocalCli,
            format,
            || Ok(broken),
            2048,
            &mut fuel(),
            &mut BaseCodec::default(),
            &mut oracle,
            &mut Scan::default(),
        )
        .unwrap();
        let entries = read_zip(bundle.bytes()).unwrap();
        let text = String::from_utf8(entries[0].1.clone()).unwrap();
        assert!(!text.contains("incomplete"));
    }
}

#[test]
fn minimal_csv_has_sorted_reproducible_zip_and_exact_manifest() {
    let run = || {
        let mut oracle = judge(|_, b| {
            if b.contains(&b',') {
                Reproduced(PIN)
            } else {
                Clean
            }
        });
        let result = shrink(
            LocalCli,
            Csv,
            || Ok("A,B,C,D\n\"a,b\",X\n"),
            2048,
            &mut fuel(),
            &mut BaseCodec::default(),
            &mut oracle,
            &mut Scan::default(),
        )
        .unwrap();
        assert_eq!(result.trials(), oracle.calls);
        result
    };
    let archive = run();
    assert_eq!(archive.bytes(), run().bytes());
    let entries = read_zip(archive.bytes()).unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].0, "case.csv");
    let case = &entries[0].1;
    assert_eq!(case.iter().filter(|&&b| b == b',').count(), 1);
    assert_eq!(case.iter().filter(|&&b| b == b'\n').count(), 1);
    assert_eq!(entries[1].0, "report.json");
    let report = JsonValue::parse_bytes(&entries[1].1, &mut fuel()).unwrap();
    assert_eq!(report.root().kind(), JsonKind::Object(6));
    assert_eq!(
        report.root().get("privacy_verified").unwrap().kind(),
        JsonKind::Bool(true)
    );
    assert_eq!(
        report.root().get("fault_code").unwrap().kind(),
        JsonKind::String("E_PARSE")
    );
    assert!(report.root().get("trials").is_none());
    assert_eq!(
        report.root().get("case_bytes").unwrap().kind(),
        JsonKind::Number(&case.len().to_string())
    );
    assert_eq!(
        report.canonical(&mut fuel()).unwrap().as_bytes(),
        entries[1].1
    );
}

#[test]
fn unsafe_width_and_metadata_findings_block_publication() {
    struct Geometry;
    impl RedactVerifier for Geometry {
        fn scan(&mut self, text: &str) -> Result<Redactions, ShrinkError> {
            if text == "w" {
                return Err(ShrinkError::Unsafe);
            }
            Ok(Redactions::default())
        }
    }
    let mut oracle = judge(|_, b| {
        if b.contains(&b'>') {
            Reproduced(PIN)
        } else {
            Clean
        }
    });
    refused(
        shrink(
            LocalCli,
            Html,
            || Ok("<p style='width:183px'>Amberlyn</p>"),
            2048,
            &mut fuel(),
            &mut BaseCodec::default(),
            &mut oracle,
            &mut Geometry,
        ),
        Unsafe,
        "E_REPORT_UNSAFE",
    );
    for (format, source) in [
        (Json, r#""report\u002ejson""#),
        (Html, r#"<div title="case.html">Quincefield</div>"#),
    ] {
        let bundle = shrink(
            LocalCli,
            format,
            || Ok(source),
            2048,
            &mut fuel(),
            &mut BaseCodec::default(),
            &mut judge(|_, _| Reproduced(PIN)),
            &mut Scan::default(),
        )
        .unwrap();
        let entries = read_zip(bundle.bytes()).unwrap();
        let text = String::from_utf8(entries[0].1.clone()).unwrap();
        assert!(
            !text.contains("report.json")
                && !text.contains("case.html")
                && !text.contains("Quincefield"),
            "{source} -> {text}"
        );
    }
}

#[test]
fn minimal_and_duplicate_key_json_inputs_publish_cleanly() {
    for source in ["{}", r#""x""#, r#"{"a":1,"a":2}"#] {
        let bundle = shrink(
            LocalCli,
            Json,
            || Ok(source),
            2048,
            &mut fuel(),
            &mut BaseCodec::default(),
            &mut judge(|_, _| Reproduced(PIN)),
            &mut Scan::default(),
        )
        .unwrap();
        let entries = read_zip(bundle.bytes()).unwrap();
        let text = String::from_utf8(entries[0].1.clone()).unwrap();
        assert!(!text.contains('x') && !text.contains("\"a\""));
    }
}

#[test]
fn no_budget_for_final_replay_means_no_archive() {
    let mut oracle = judge(|_, bytes| {
        if bytes.contains(&b'#') {
            Reproduced(PIN)
        } else {
            Clean
        }
    });
    refused(
        shrink(
            LocalCli,
            Markdown,
            || Ok("# Lindenhurst\n\nBilling details"),
            7,
            &mut fuel(),
            &mut BaseCodec::default(),
            &mut oracle,
            &mut Scan::default(),
        ),
        Limit,
        "E_REPORT_LIMIT",
    );
    assert_eq!(oracle.calls, 7);
}

#[test]
fn pandoc_api_version_integers_never_copy_private_numbers_into_bundle() {
    let sample_payload = "ZEPHYRINE QUILLFEATHER 523-41-9087 +1 415 555 0134";
    let codes: Vec<String> = sample_payload.bytes().map(|b| b.to_string()).collect();
    let encoded_payload = format!(
        r#"{{"pandoc-api-version":[{}],"meta":{{}},"blocks":[]}}"#,
        codes.join(",")
    );
    let zeros = vec!["0"; sample_payload.len()].join(",");
    let expected_array = format!(r#""pandoc-api-version":[{zeros}]"#);
    let mut keep_all = judge(|_, bytes| {
        if bytes.windows(18).any(|w| w == b"pandoc-api-version")
            && bytes.iter().filter(|&&b| b == b',').count() >= sample_payload.len() - 1
        {
            Reproduced(PIN)
        } else {
            Clean
        }
    });
    let bundle = shrink(
        LocalCli,
        Json,
        || Ok(encoded_payload.as_str()),
        2048,
        &mut fuel(),
        &mut BaseCodec::default(),
        &mut keep_all,
        &mut Scan::default(),
    )
    .unwrap();
    let text = String::from_utf8(read_zip(bundle.bytes()).unwrap()[0].1.clone()).unwrap();
    assert!(
        text.contains(&expected_array),
        "expected zeroed version array, got: {text}"
    );
    for forbidden in ["90", "69", "80", "52", "41", "87", "34"] {
        assert!(
            !text.contains(forbidden),
            "private integer {forbidden} leaked into bundle: {text}"
        );
    }

    for (source, expected_fragment, forbidden_fragments) in [
        (
            r#"{"pandoc-api-version":[1,17,5,4],"meta":{},"blocks":[]}"#,
            r#""pandoc-api-version":[1,0,0,0]"#,
            &["17", "5", "4"][..],
        ),
        (
            r#"{"pandoc-api-version":[1,24,52,34,19,8,7],"meta":{},"blocks":[]}"#,
            r#""pandoc-api-version":[1,24,0,0,0,0,0]"#,
            &["52", "34", "19", "8", "7"][..],
        ),
        (
            r#"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[]}"#,
            r#""pandoc-api-version":[1,24,0,0]"#,
            &["23", ",1,", ",2]"][..],
        ),
        (
            r#"{"pandoc-api-version":[1,24],"pandoc-api-version":[52,34,19,8,7],"meta":{},"blocks":[]}"#,
            r#""pandoc-api-version":[0,0,0,0,0]"#,
            &["52", "34", "19", "8", "7"][..],
        ),
    ] {
        let commas = source.bytes().filter(|&b| b == b',').count();
        let mut preserve_shape = judge(|_, bytes| {
            if bytes.iter().filter(|&&b| b == b',').count() >= commas {
                Reproduced(PIN)
            } else {
                Clean
            }
        });
        let bundle = shrink(
            LocalCli,
            Json,
            || Ok(source),
            2048,
            &mut fuel(),
            &mut BaseCodec::default(),
            &mut preserve_shape,
            &mut Scan::default(),
        )
        .unwrap();
        let text = String::from_utf8(read_zip(bundle.bytes()).unwrap()[0].1.clone()).unwrap();
        assert!(
            text.contains(expected_fragment),
            "{source} -> expected {expected_fragment} in {text}"
        );
        for fragment in forbidden_fragments {
            assert!(
                !text.contains(fragment),
                "{source} -> leaked {fragment} in {text}"
            );
        }
    }
}

#[test]
fn latex_parameters_and_macro_loops_preserve_fault_without_leaking_digits_or_names() {
    let param_source =
        r"\documentclass{article}\begin{document}\section{Secret #5#2#3#4}\end{document}";
    let mut param_oracle = judge(|_, bytes| {
        if bytes
            .windows(2)
            .any(|w| w[0] == b'#' && (b'1'..=b'9').contains(&w[1]))
        {
            Reproduced(PIN)
        } else {
            Clean
        }
    });
    let bundle = shrink(
        LocalCli,
        Latex,
        || Ok(param_source),
        2048,
        &mut fuel(),
        &mut BaseCodec::default(),
        &mut param_oracle,
        &mut Scan::default(),
    )
    .unwrap();
    let text = String::from_utf8(read_zip(bundle.bytes()).unwrap()[0].1.clone()).unwrap();
    assert!(text.contains("#1"), "expected normalized #1 in: {text}");
    for leaked in ["Secret", "#5", "#2", "#3", "#4"] {
        assert!(!text.contains(leaked), "leaked {leaked} in: {text}");
    }

    for (source, leaked_name) in [
        (r"\def\secretloop{\secretloop}\secretloop", "secretloop"),
        (
            r"\newcommand{\secretarg}[2]{\secretarg{#1}{#2}}\secretarg{Alice}{Bob}",
            "secretarg",
        ),
    ] {
        let mut loop_oracle = judge(|_, bytes| {
            let s = core::str::from_utf8(bytes).unwrap_or("");
            if s.matches("\\mza").count() >= 3 || s.matches(leaked_name).count() >= 3 {
                Reproduced(PIN)
            } else {
                Clean
            }
        });
        let bundle = shrink(
            LocalCli,
            Latex,
            || Ok(source),
            2048,
            &mut fuel(),
            &mut BaseCodec::default(),
            &mut loop_oracle,
            &mut Scan::default(),
        )
        .unwrap();
        let text = String::from_utf8(read_zip(bundle.bytes()).unwrap()[0].1.clone()).unwrap();
        assert!(text.contains("\\mza"), "{source} -> {text}");
        assert!(
            !text.contains(leaked_name) && !text.contains("Alice") && !text.contains("Bob"),
            "{source} -> leaked into {text}"
        );
    }
}

fn stored_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for &(name, data) in entries {
        let offset = u32::try_from(out.len()).unwrap();
        let crc = support::crc32(data);
        let len = u32::try_from(data.len()).unwrap();
        let nlen = u16::try_from(name.len()).unwrap();
        out.extend_from_slice(b"PK\x03\x04\x14\x00\x00\x08\x00\x00\x00\x00\x21\x00");
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&nlen.to_le_bytes());
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(data);

        central.extend_from_slice(b"PK\x01\x02\x2d\x00\x14\x00\x00\x08\x00\x00\x00\x00\x21\x00");
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&len.to_le_bytes());
        central.extend_from_slice(&len.to_le_bytes());
        central.extend_from_slice(&nlen.to_le_bytes());
        central.extend_from_slice(&[0; 12]);
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name.as_bytes());
    }
    let cd_offset = u32::try_from(out.len()).unwrap();
    let cd_len = u32::try_from(central.len()).unwrap();
    let count = u16::try_from(entries.len()).unwrap();
    out.extend_from_slice(&central);
    out.extend_from_slice(b"PK\x05\x06\x00\x00\x00\x00");
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&cd_len.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&[0, 0]);
    out
}

fn docx_with(extra: &[(&str, &[u8])], extra_types: &str, extra_rels: &str) -> Vec<u8> {
    const O: &str = "http://schemas.openxmlformats.org/";
    let ct = format!(
        r#"<Types xmlns="{O}package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/>{extra_types}</Types>"#
    );
    let rels = format!(
        r#"<Relationships xmlns="{O}package/2006/relationships"><Relationship Id="r0" Type="{O}officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>{extra_rels}</Relationships>"#
    );
    let doc = format!(
        r#"<w:document xmlns:w="{O}wordprocessingml/2006/main"><w:body><w:p/></w:body></w:document>"#
    );
    let mut parts: Vec<(&str, &[u8])> = vec![
        ("[Content_Types].xml", ct.as_bytes()),
        ("_rels/.rels", rels.as_bytes()),
        ("word/document.xml", doc.as_bytes()),
    ];
    parts.extend_from_slice(extra);
    stored_zip(&parts)
}

#[test]
fn opc_many_attributes_charges_sort_fuel_and_respects_deadline() {
    use std::fmt::Write;
    let mut xml = String::from("<a");
    for i in 0..40_000usize {
        let _ = write!(xml, " a{i:x}=\"\"");
    }
    xml.push_str("/>");
    let docx = docx_with(&[("customXml/item1.xml", xml.as_bytes())], "", "");

    let mut f = Fuel::new(512 << 20, 1 << 30, 96);
    let start_steps = f.steps_left();
    let bundle = shrink(
        LocalCli,
        Docx,
        || Ok(docx.as_slice()),
        MAX_TRIALS,
        &mut f,
        &mut BaseCodec::default(),
        &mut judge(|_, _| Reproduced(PIN)),
        &mut Scan::default(),
    )
    .unwrap();
    let used = start_steps - f.steps_left();
    assert!(
        used >= 40_000 * 16,
        "expected O(n log n) attribute sort fuel >= 640000, got {used}"
    );
    assert!(!bundle.bytes().is_empty());

    let mut tight = Fuel::new(512 << 20, 1_500_000, 96);
    refused(
        shrink(
            LocalCli,
            Docx,
            || Ok(docx.as_slice()),
            MAX_TRIALS,
            &mut tight,
            &mut BaseCodec::default(),
            &mut judge(|_, _| Reproduced(PIN)),
            &mut Scan::default(),
        ),
        Limit,
        "E_REPORT_LIMIT",
    );

    struct ExpireInParse {
        checks: usize,
        runs: usize,
    }
    impl FaultOracle for ExpireInParse {
        fn run(&mut self, _: &[u8]) -> FaultPredicate {
            self.runs += 1;
            Reproduced(PIN)
        }
        fn expired(&mut self) -> bool {
            self.checks += 1;
            self.runs >= 3 && self.checks >= 12
        }
    }
    let mut exp = ExpireInParse { checks: 0, runs: 0 };
    refused(
        shrink(
            LocalCli,
            Docx,
            || Ok(docx.as_slice()),
            MAX_TRIALS,
            &mut Fuel::new(512 << 20, 1 << 30, 96),
            &mut BaseCodec::default(),
            &mut exp,
            &mut Scan::default(),
        ),
        Limit,
        "E_REPORT_LIMIT",
    );
    assert_eq!(exp.runs, 3);

    let dup_xml = format!("{} a0=\"\"/>", &xml[..xml.len() - 2]);
    let dup_docx = docx_with(&[("customXml/item1.xml", dup_xml.as_bytes())], "", "");
    refused(
        shrink(
            LocalCli,
            Docx,
            || Ok(dup_docx.as_slice()),
            MAX_TRIALS,
            &mut Fuel::new(512 << 20, 1 << 30, 96),
            &mut BaseCodec::default(),
            &mut judge(|_, _| Reproduced(PIN)),
            &mut Scan::default(),
        ),
        Unsafe,
        "E_REPORT_UNSAFE",
    );
}

#[test]
fn opc_many_members_rels_and_overrides_charge_sort_fuel() {
    use std::fmt::Write;
    let names: Vec<String> = (0..32_000usize)
        .map(|i| format!("customXml/i{:06}.xml", 32_000 - i))
        .collect();
    let extra: Vec<(&str, &[u8])> = names
        .iter()
        .map(|n| (n.as_str(), b"<a/>".as_slice()))
        .collect();
    let members_docx = docx_with(&extra, "", "");

    let mut f = Fuel::new(512 << 20, 1 << 30, 96);
    let start_steps = f.steps_left();
    shrink(
        LocalCli,
        Docx,
        || Ok(members_docx.as_slice()),
        MAX_TRIALS,
        &mut f,
        &mut BaseCodec::default(),
        &mut judge(|_, _| Reproduced(PIN)),
        &mut Scan::default(),
    )
    .unwrap();
    let used = start_steps - f.steps_left();
    assert!(
        used >= 32_000 * 15,
        "expected O(n log n) member sort fuel >= 480000, got {used}"
    );

    let mut overrides = String::new();
    let mut rels = String::new();
    for i in 1..=20_000usize {
        let _ = write!(
            overrides,
            r#"<Override PartName="/customXml/p{i:06}.xml" ContentType="application/xml"/>"#
        );
        let _ = write!(
            rels,
            r#"<Relationship Id="r{i:06}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/customXml" Target="customXml/p{i:06}.xml"/>"#
        );
    }
    let meta_docx = docx_with(&[], &overrides, &rels);
    let mut f2 = Fuel::new(512 << 20, 1 << 30, 96);
    let start_steps2 = f2.steps_left();
    shrink(
        LocalCli,
        Docx,
        || Ok(meta_docx.as_slice()),
        MAX_TRIALS,
        &mut f2,
        &mut BaseCodec::default(),
        &mut judge(|_, _| Reproduced(PIN)),
        &mut Scan::default(),
    )
    .unwrap();
    let used2 = start_steps2 - f2.steps_left();
    assert!(
        used2 >= 20_000 * 15 * 2,
        "expected O(n log n) override and rel sort fuel >= 600000, got {used2}"
    );

    let dup_override = docx_with(
        &[],
        r#"<Override PartName="/customXml/a.xml" ContentType="application/xml"/><Override PartName="/CUSTOMXML/A.XML" ContentType="application/xml"/>"#,
        "",
    );
    refused(
        shrink(
            LocalCli,
            Docx,
            || Ok(dup_override.as_slice()),
            MAX_TRIALS,
            &mut Fuel::new(512 << 20, 1 << 30, 96),
            &mut BaseCodec::default(),
            &mut judge(|_, _| Reproduced(PIN)),
            &mut Scan::default(),
        ),
        Unsafe,
        "E_REPORT_UNSAFE",
    );

    let dup_rel = docx_with(
        &[],
        "",
        r#"<Relationship Id="r0" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/customXml" Target="customXml/a.xml"/>"#,
    );
    refused(
        shrink(
            LocalCli,
            Docx,
            || Ok(dup_rel.as_slice()),
            MAX_TRIALS,
            &mut Fuel::new(512 << 20, 1 << 30, 96),
            &mut BaseCodec::default(),
            &mut judge(|_, _| Reproduced(PIN)),
            &mut Scan::default(),
        ),
        Unsafe,
        "E_REPORT_UNSAFE",
    );
}

#[test]
fn opc_accepts_nesting_96_trash_part_ns_char_refs_and_rejects_malformed_xml() {
    let depth_96 = format!("{}{}", "<a>".repeat(96), "</a>".repeat(96));
    let docx_96 = docx_with(&[("customXml/item1.xml", depth_96.as_bytes())], "", "");
    shrink(
        LocalCli,
        Docx,
        || Ok(docx_96.as_slice()),
        MAX_TRIALS,
        &mut Fuel::new(512 << 20, usize::MAX, 96),
        &mut BaseCodec::default(),
        &mut judge(|_, _| Reproduced(PIN)),
        &mut Scan::default(),
    )
    .unwrap();

    let depth_97 = format!("{}{}", "<a>".repeat(97), "</a>".repeat(97));
    let docx_97 = docx_with(&[("customXml/item1.xml", depth_97.as_bytes())], "", "");
    refused(
        shrink(
            LocalCli,
            Docx,
            || Ok(docx_97.as_slice()),
            MAX_TRIALS,
            &mut Fuel::new(512 << 20, usize::MAX, 96),
            &mut BaseCodec::default(),
            &mut judge(|_, _| Reproduced(PIN)),
            &mut Scan::default(),
        ),
        Limit,
        "E_REPORT_LIMIT",
    );

    let trash_ok = docx_with(&[("[trash]/0000.dat", b"x")], "", "");
    let bundle = shrink(
        LocalCli,
        Docx,
        || Ok(trash_ok.as_slice()),
        MAX_TRIALS,
        &mut Fuel::new(512 << 20, usize::MAX, 96),
        &mut BaseCodec::default(),
        &mut judge(|_, _| Reproduced(PIN)),
        &mut Scan::default(),
    )
    .unwrap();
    let case_zip = read_zip(&read_zip(bundle.bytes()).unwrap()[0].1).unwrap();
    assert!(!case_zip.iter().any(|(n, _)| n.contains("[trash]")));

    let trash_bad = docx_with(&[("[trash]/bad.dat", b"x")], "", "");
    refused(
        shrink(
            LocalCli,
            Docx,
            || Ok(trash_bad.as_slice()),
            MAX_TRIALS,
            &mut Fuel::new(512 << 20, usize::MAX, 96),
            &mut BaseCodec::default(),
            &mut judge(|_, _| Reproduced(PIN)),
            &mut Scan::default(),
        ),
        Unsafe,
        "E_REPORT_UNSAFE",
    );

    for valid in [
        r#"<a xmlns:p="&#117;" p:x="1"/>"#,
        r#"<a xmlns="&#117;"/>"#,
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><a/>"#,
    ] {
        let docx = docx_with(&[("customXml/item1.xml", valid.as_bytes())], "", "");
        shrink(
            LocalCli,
            Docx,
            || Ok(docx.as_slice()),
            MAX_TRIALS,
            &mut Fuel::new(512 << 20, usize::MAX, 96),
            &mut BaseCodec::default(),
            &mut judge(|_, _| Reproduced(PIN)),
            &mut Scan::default(),
        )
        .unwrap();
    }

    for malformed in [
        "<\u{00b7}a/>",
        "<a\u{00d7}/>",
        "<?xml?><a/>",
        r#"<a xmlns:p="&#117;" xmlns:q="u" p:x="1" q:x="2"/>"#,
    ] {
        let docx = docx_with(&[("customXml/item1.xml", malformed.as_bytes())], "", "");
        refused(
            shrink(
                LocalCli,
                Docx,
                || Ok(docx.as_slice()),
                MAX_TRIALS,
                &mut Fuel::new(512 << 20, usize::MAX, 96),
                &mut BaseCodec::default(),
                &mut judge(|_, _| Reproduced(PIN)),
                &mut Scan::default(),
            ),
            Unsafe,
            "E_REPORT_UNSAFE",
        );
    }
}
