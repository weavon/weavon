//! Prints RFC 12 reports with RFC 7 certificates, one JSON record per line.
//!
//! Verdicts, offsets, tiles, grammar pins and charges come from the library.
//! The source file, process identities, timings and proof digests are synthetic.

#[path = "../tests/support/mod.rs"]
mod support;

use weavon_base::{
    Fuel,
    hash::{Digest32, Sha256},
    json::JsonValue,
};
use weavon_safe_output::{
    AcceptResult::*, ActiveActionCode::Rewritten, ActiveCoverRef, CanonicalAtomRef, GrammarId,
    PreservationVerdict::*, TileKind, accept, descriptor, verify_preservation,
};

type Words = [(&'static str, &'static str)];

const LIMIT: usize = 16_000_000;
const SOURCE: &[u8] = b"synthetic source file";
const SENTENCE: &Words = &[("a_1", "Do"), ("a_2", "not"), ("a_3", "pay.")];
const SHORTER: &Words = &[("a_1", "Do"), ("a_3", "pay.")];
const REORDERED: &Words = &[("a_2", "not"), ("a_1", "Do"), ("a_3", "pay.")];

fn fuel() -> Fuel {
    Fuel::new(LIMIT, LIMIT, 32)
}

fn canonical(value: &str) -> String {
    let mut fuel = fuel();
    let value = JsonValue::parse(value, &mut fuel).expect(value);
    value.canonical(&mut fuel).unwrap()
}

fn digest(value: &str) -> Digest32 {
    Sha256::digest(canonical(value).as_bytes())
}

fn blob(bytes: &[u8]) -> String {
    let hash = Sha256::digest(bytes);
    format!(r#""digest_sha256":"{hash}","byte_size":{}"#, bytes.len())
}

fn list(rows: impl Iterator<Item = String>) -> String {
    format!("[{}]", rows.collect::<Vec<_>>().join(","))
}

fn row((id, text): &(&str, &str)) -> String {
    let paint = Sha256::digest(b"paint");
    format!(
        r#"{{"page":1,"atom_id":"{id}","kind":"glyph_run","owner_id":"paragraph.1",
        "role":"body_text","paint_sha256":"{paint}","semantics":"{text}"}}"#
    )
}

fn atom(&(atom_id, text): &(&'static str, &'static str)) -> CanonicalAtomRef<'static> {
    CanonicalAtomRef {
        page: 1,
        atom_id,
        kind_code: 0,
        owner_id: "paragraph.1",
        role_code: 0,
        paint_sha256: Sha256::digest(b"paint"),
        semantics_sha256: Sha256::digest(text.as_bytes()),
    }
}

fn coverage(unit: &str, side: &str, population: Digest32, covered: u64, total: u64) -> String {
    let applicability = if total == 0 {
        r#""inapplicable","inapplicable_reason":"empty_population""#
    } else {
        r#""applicable""#
    };
    format!(
        r#"{{"unit":"{unit}","population_source":"independent.{side}","covered":{covered},
        "population_digest":"{population}","total":{total},"applicability":{applicability}}}"#
    )
}

fn certificate(claim: &str, body: &str, coverage: &str, candidate: &[u8], policy: &str) -> String {
    let (source, result) = (Sha256::digest(SOURCE), Sha256::digest(candidate));
    let artifact = Sha256::digest(body.as_bytes());
    let id = &digest(&format!(r#"["{claim}","{artifact}"]"#)).to_string()[..32];
    format!(
        r#"{{"schema":"weavon.certificate","schema_version":"1.0","certificate_id":"cert_{id}",
        "claim":"{claim}","inputs":[{{"role":"source","artifact_id":"fixture",{}}}],
        "output":{{"role":"result","artifact_id":"{claim}",{}}},
        "policy":{{"policy_id":"{policy}","policy_version":"1.0.0","policy_digest_sha256":"{}"}},
        "revision":{{"revision_id":"fixture","source_tree_digest_sha256":"{source}","generation":1}},
        "checker_version":"1.0.0","producer":"weavon-disarm","coverage":{coverage},
        "evidence":{{"kind":"digest_binding","artifact_schema":"weavon.disarm_report",
        "artifact_digest_sha256":"{artifact}","artifact_bytes":{},"proof_profile":"replay.{claim}",
        "bound_digests":[{{"label":"source","digest_sha256":"{source}"}},
        {{"label":"result","digest_sha256":"{result}"}}]}}}}"#,
        blob(SOURCE),
        blob(candidate),
        digest(&format!(r#""{policy}""#)),
        body.len()
    )
}

fn report(
    acceptor_loc: u32,
    grammar: GrammarId,
    candidate: &[u8],
    (original, rebuilt): (&Words, &Words),
    link: bool,
) -> String {
    let id = descriptor(grammar);
    let (pin, policy) = (id.grammar_sha256, id.policy_id);
    let format = id.wire_name.split('.').nth(1).unwrap();
    let result = Sha256::digest(candidate);
    let mut fuel = fuel();
    let (consumed, rejection) = match accept(grammar, candidate, &mut fuel).unwrap() {
        Accepted { consumed_bytes, .. } => (consumed_bytes, None),
        Rejected {
            consumed_bytes,
            rejection_offset,
            ..
        } => (consumed_bytes, Some(rejection_offset)),
    };

    let part = r#"{"id":"link","kind":"external_link","location":"page/1/a_2",
        "covered_atoms":[{"page":1,"atom_id":"a_2"}]}"#;
    let shown = if rejection.is_none() {
        list(rebuilt.iter().filter(|(id, _)| *id == "a_2").map(row))
    } else {
        "null".into()
    };
    let replacement = digest(&format!(r#"["{result}",{part},{shown}]"#));
    let action = format!(
        r#"{{"id":"link","action":"rewritten","replacement_sha256":"{replacement}",
        "covered_atoms":[{{"page":1,"atom_id":"a_2"}}]}}"#
    );
    let (parts, actions) = if link {
        (part, action.as_str())
    } else {
        ("", "")
    };

    let atoms = [original, rebuilt].map(|words| words.iter().map(atom).collect::<Vec<_>>());
    let counts = [original, rebuilt].map(|words| [words.len() as u64]);
    let cover = [ActiveCoverRef {
        action: Rewritten,
        covered_keys: &[(1, "a_2")],
    }];
    let cover = if link { &cover[..] } else { &[] };
    let verdict = verify_preservation(
        &atoms[0], &atoms[1], &counts[0], &counts[1], cover, &mut fuel,
    );
    let (reason, tiles, covered, total) = match verdict.unwrap() {
        Preserved {
            tiles,
            covered,
            total,
        } => ("none", Some(tiles), covered, total),
        ContentChanged {
            tiles,
            covered,
            total,
        } => ("content_changed", Some(tiles), covered, total),
        EmptyPopulation => ("empty_population", None, 0, 0),
        InvalidCoverInvariant(at) => panic!("invalid cover at {at:?}"),
    };
    let tiles = tiles.iter().flat_map(|tiles| tiles.iter()).map(|tile| {
        let kind = match tile.kind {
            TileKind::Same => "same",
            TileKind::Changed => "changed",
            TileKind::InputOnly => "input_only",
            TileKind::ReferenceOnly => "reference_only",
        };
        let (page, atom) = (tile.page, tile.atom_id);
        format!(r#"{{"page":{page},"atom_id":"{atom}","kind":"{kind}"}}"#)
    });
    let rows = [original, rebuilt].map(|words| list(words.iter().map(row)));
    let inventory = coverage("atom", "original", digest(&rows[0]), covered, total);
    let preservation = format!(
        r#"{{"page_diff":{{"schema":"weavon.page_diff","schema_version":"1.0",
        "profile":"disarm_preservation","digest_sha256":"{}","input_sha256":"{result}",
        "reference_sha256":"{}","input_pages":1,"reference_pages":1,"tolerance_pt":0,
        "input_atom_counts":{:?},"reference_atom_counts":{:?}}},"original":{},
        "reconstructed":{},"tiles":{},"coverage":{inventory}}}"#,
        Sha256::digest(b"page diff"),
        Sha256::digest(SOURCE),
        counts[1],
        counts[0],
        rows[0],
        rows[1],
        list(tiles)
    );
    let (reason, preservation) = match rejection {
        Some(_) => ("unsafe_bytes", "null".into()),
        None => (reason, preservation),
    };
    let end = match reason {
        "none" => format!(r#""released","output":{{{}}}"#, blob(candidate)),
        _ => r#""refused""#.into(),
    };
    let offset = rejection.map_or("null".into(), |at| at.to_string());
    let charged = LIMIT - fuel.steps_left();
    let bytes = LIMIT - fuel.bytes_left();
    let proof = |name: &str| Sha256::digest(name.as_bytes());
    let body = canonical(&format!(
        r#"{{"schema":"weavon.disarm_report","schema_version":"1.0","revision_id":"fixture",
        "generation":1,"profile":{{"format":"{format}","grammar":"{}","policy":"{policy}",
        "grammar_sha256":"{pin}"}},"build":{{"proof_binary_sha256":"{}",
        "acceptor_loc":{acceptor_loc},"safe_bytes_verus_sha256":"{}",
        "preservation_verus_sha256":"{}","fuel_kani_sha256":"{}"}},"input":{{{}}},
        "isolation":{{"parent_pid":21,"reader_pid":22,"checker_pid":23,
        "reader_access":"input_only","transport":"bounded_pipe","publisher":"release_checker",
        "sandbox_sha256":"{}"}},"budget":{{"fuel_limit":{LIMIT},"fuel_reserved":{charged},
        "fuel_denied":0,"memory_limit_bytes":{LIMIT},"peak_bytes":{bytes},"live_bytes":0,
        "allocation_denied_bytes":0,"timeout_ms":100,"elapsed_ms":7}},
        "transcript":{{"reader_pid":22,"input_sha256":"{}","termination":"complete",
        "active_parts":[{parts}],"candidate":{{{}}}}},"active_inventory":[{parts}],
        "dispositions":[{actions}],"safe_bytes":{{"checker_pid":23,"candidate_sha256":"{result}",
        "grammar_sha256":"{pin}","consumed_bytes":{consumed},"rejection_offset":{offset}}},
        "preservation":{preservation},"reason":"{reason}","decision":{end}}}"#,
        id.wire_name,
        proof("binary"),
        proof("acceptor proof"),
        proof("preservation proof"),
        proof("fuel proof"),
        blob(SOURCE),
        proof("sandbox"),
        Sha256::digest(SOURCE),
        blob(candidate)
    ));
    let size = candidate.len() as u64;
    let whole = coverage("byte", "candidate", result, size, size);
    let claims = [("safe_output", &whole), ("content_preserved", &inventory)];
    let claims = &claims[..match reason {
        "unsafe_bytes" => 0,
        "none" => 2,
        _ => 1,
    }];
    let envelopes = claims
        .iter()
        .map(|(claim, coverage)| certificate(claim, &body, coverage, candidate, policy));
    let open = body.strip_suffix('}').unwrap();
    canonical(&format!(r#"{open},"certificates":{}}}"#, list(envelopes)))
}

fn main() {
    let count = std::env::args().nth(1).and_then(|text| text.parse().ok());
    let count = count.expect("usage: disarm_report ACCEPTOR_LOC");
    for (grammar, mut file) in support::fixtures() {
        for words in [
            (SENTENCE, SENTENCE),
            (SENTENCE, SHORTER),
            (SENTENCE, REORDERED),
            (&[], &[]),
        ] {
            println!("{}", report(count, grammar, &file, words, false));
        }
        println!(
            "{}",
            report(count, grammar, &file, (SENTENCE, SENTENCE), true)
        );
        file.push(0);
        println!(
            "{}",
            report(count, grammar, &file, (SENTENCE, SENTENCE), true)
        );
    }
}
