//! One valid certificate for each claim, with the files that back it.

pub mod edits;
pub mod json;
pub mod norm;

use json::Json;
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
};
use weavon_base::{Fuel, hash::Sha256};
use weavon_proof_check::{
    Buf, D, Error, Profile, R, V,
    cost::{LayoutPin, verify_layout},
    coverage::{Pins, credit},
    disarm, envelope,
    norm::{Bundle, emit, graph, replay},
    wire::{CheckerResult, replay_certificate},
};

pub fn fuel() -> Fuel {
    Fuel::new(1 << 28, usize::MAX, 64)
}
pub fn v<T>(all: impl IntoIterator<Item = T>) -> V<T> {
    let mut out = V::new();
    for x in all {
        out.push(x, &mut fuel()).unwrap();
    }
    out
}
pub fn hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest
        .as_bytes()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
fn string(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).unwrap()
}

/// Files by digest and fresh answers by profile and request.
#[derive(Default)]
pub struct Host {
    files: BTreeMap<D, Vec<u8>>,
    /// The role and the identifier of each known file, after [`Host::freeze`].
    names: BTreeSet<(String, String, D)>,
    frozen: bool,
    observed: BTreeMap<(String, D), Vec<u8>>,
    /// Answer each request of a known profile, so that only the comparison can refuse.
    pub lenient: bool,
}

impl Host {
    /// Store a file and return its pin.
    pub fn add(&mut self, bytes: &[u8]) -> (String, usize) {
        self.files.insert(Sha256::digest(bytes), bytes.to_vec());
        (hex(bytes), bytes.len())
    }
    /// Store the answer to the question of [`question`].
    pub fn answer(&mut self, question: &Json, answer: &str) {
        let request = Sha256::digest(question.write().as_bytes());
        let key = (question["profile"].text().into(), request);
        self.observed.insert(key, answer.into());
    }
    /// Keep the names that the valid certificate used and refuse each other name.
    fn freeze(
        host: Self,
        certificate: &str,
        check: impl Fn(&str, &mut Self) -> R<()>,
    ) -> RefCell<Self> {
        let mut host = host;
        check(certificate, &mut host).unwrap();
        host.frozen = true;
        RefCell::new(host)
    }
}

fn copy(bytes: Option<&Vec<u8>>, f: &mut Fuel) -> R<Buf> {
    let mut out = Buf::new();
    out.extend_from_slice(bytes.ok_or(Error::Evidence)?, f)?;
    Ok(out)
}

impl Pins for Host {
    fn load(&mut self, role: &str, id: &str, digest: D, f: &mut Fuel) -> R<Buf> {
        let name = (role.to_owned(), id.to_owned(), digest);
        if self.frozen && !self.names.contains(&name) {
            return Err(Error::Evidence);
        }
        self.names.insert(name);
        copy(self.files.get(&digest), f)
    }
    fn observe(&mut self, profile: &str, request: D, f: &mut Fuel) -> R<Buf> {
        let known =
            |x: &(&(String, D), &Vec<u8>)| x.0.0 == profile && (self.lenient || x.0.1 == request);
        copy(self.observed.iter().find(known).map(|x| x.1), f)
    }
}

/// The question behind a certificate, from the definition in README.md.
pub fn question(x: &Json, operation: &str) -> Json {
    let claim = x["claim"].text();
    let profile = match operation {
        "join" | "height_bound" => "replay.cost_table".into(),
        "glyph" => "pdf.glyph-v1".into(),
        _ => format!("replay.{claim}"),
    };
    let mut q = Json::parse(
        r#"{"profile_version":"1.0.0","schema":"weavon.replay_request","schema_version":"1.0"}"#,
    );
    for key in ["claim", "inputs", "policy", "revision"] {
        q[key] = x[key].clone();
    }
    if operation == "report" {
        q["inputs"].list().retain(|x| x["role"].text() != "report");
    }
    if operation != "glyph" {
        q["output"] = x["output"].clone();
    }
    let coverage = &x["coverage"];
    q["population"] = Json::parse("{}");
    q["population"]["digest_sha256"] = coverage["population_digest"].clone();
    q["population"]["source"] = coverage["population_source"].clone();
    q["population"]["unit"] = coverage["unit"].clone();
    q["operation"] = operation.into();
    q["profile"] = profile.as_str().into();
    q
}

type Check = Box<dyn Fn(&str, &mut Fuel) -> R<()>>;

/// A certificate and the strongest replay that its claim has.
pub struct Fixture {
    pub name: &'static str,
    pub certificate: String,
    /// Whether the replay also reads the case, the report or the population.
    pub grounded: bool,
    pub check: Check,
}

/// Every claim of RFC 7 v1.0 and the glyph claim of v1.1, which comes last.
pub fn all() -> Vec<Fixture> {
    let mut all = vec![
        clash("norm_clash_farkas", norm::escrow()),
        clash("norm_clash_split", norm::half()),
        impossible("norm_impossible_farkas", norm::escrow()),
        impossible("norm_impossible_split", norm::half()),
        optimum(),
        too_full(),
        figure(),
        living(),
    ];
    all.extend(disarmed());
    all.extend(ledgers());
    all.extend(bindings());
    all.push(glyph());
    all
}

/// Every norm fixture as an RFC 10 graph that holds its replayed clash.
pub fn graphs() -> Vec<(&'static str, String)> {
    let cases = [
        ("farkas", norm::escrow()),
        ("split_farkas", norm::half()),
        ("euf_deontic_derivation", norm::unlocked()),
    ];
    let graph = |(name, (case, clash)): (_, (norm::Case, _))| {
        let instance = case.decode(&mut Host::default(), &mut fuel()).unwrap();
        let bundle = emit(&instance, &clash, &mut fuel()).unwrap();
        let graph = graph(&instance, &[&bundle], &mut fuel()).unwrap();
        (name, string(&graph))
    };
    cases.map(graph).into()
}

/// The keys that would let a certificate carry its own verdict.
pub const VERDICTS: [&str; 14] = [
    "verdict",
    "passed",
    "valid",
    "status",
    "is_valid",
    "checked",
    "accepted",
    "ok",
    "pass",
    "outcome",
    "decision",
    "verified",
    "proof_status",
    "checker_verdict",
];

/// The standalone replay of one envelope.
pub fn standalone(certificate: &str, f: &mut Fuel) -> R<()> {
    match replay_certificate(certificate.as_bytes(), f)? {
        CheckerResult::Rejected => Err(Error::Mismatch),
        _ => Ok(()),
    }
}
fn alone(name: &'static str, certificate: String) -> Fixture {
    Fixture {
        name,
        certificate,
        grounded: false,
        check: Box::new(standalone),
    }
}
fn credited(name: &'static str, certificate: String, host: Host) -> Fixture {
    let check = |x: &str, host: &mut Host, f: &mut Fuel| credit(x.as_bytes(), host, f).map(|_| ());
    let host = Host::freeze(host, &certificate, |x, host| check(x, host, &mut fuel()));
    Fixture {
        name,
        certificate,
        grounded: true,
        check: Box::new(move |x, f| check(x, &mut host.borrow_mut(), f)),
    }
}

/// The finding is pinned again to each altered certificate.
fn clash(
    name: &'static str,
    (case, clash): (norm::Case, weavon_proof_check::norm::Clash),
) -> Fixture {
    let mut host = Host::default();
    let instance = case.decode(&mut host, &mut fuel()).unwrap();
    let bundle = emit(&instance, &clash, &mut fuel()).unwrap();
    let finding = string(&bundle.finding);
    let certificate = string(bundle.certificate.as_ref().unwrap());
    let deletions = string(&bundle.deletion_inputs);
    let check = move |x: &str, host: &mut Host, f: &mut Fuel| {
        let mut finding = Json::parse(&finding);
        finding["certificate_digest_sha256"] = hex(x.as_bytes()).as_str().into();
        let bytes = |s: &str| v(s.bytes());
        let bundle = Bundle {
            finding: bytes(&finding.write()),
            certificate: Some(bytes(x)),
            deletion_inputs: bytes(&deletions),
        };
        replay(&instance, &bundle, host, f)
    };
    let host = Host::freeze(host, &certificate, |x, host| check(x, host, &mut fuel()));
    Fixture {
        name,
        certificate,
        grounded: true,
        check: Box::new(move |x, f| check(x, &mut host.borrow_mut(), f)),
    }
}

/// The same witness also proves that no outcome satisfies every norm.
fn impossible(name: &'static str, case: (norm::Case, weavon_proof_check::norm::Clash)) -> Fixture {
    let mut certificate = Json::parse(&clash(name, case).certificate);
    certificate["claim"] = "norm_impossible".into();
    certificate["evidence"].map().remove("witness_timeline");
    alone(name, certificate.write())
}

/// Build an envelope over stored files. Pins are `(role, bytes)` and the output is last.
fn certificate(
    host: &mut Host,
    claim: &str,
    pins: &[(&str, &[u8])],
    policy: &str,
    coverage: &str,
    evidence: &str,
) -> Json {
    let mut pin = |(role, bytes): &(&str, &[u8])| {
        let (digest, size) = host.add(bytes);
        format!(
            r#"{{"role":"{role}","artifact_id":"{role}.bin","digest_sha256":"{digest}",
            "byte_size":{size}}}"#
        )
    };
    let pins: Vec<_> = pins.iter().map(&mut pin).collect();
    let (output, inputs) = pins.split_last().unwrap();
    let (policy_digest, _) = host.add(format!("\"{policy}\"").as_bytes());
    let source = &Json::parse(&pins[0])["digest_sha256"];
    Json::parse(&format!(
        r#"{{"schema":"weavon.certificate","schema_version":"1.0",
        "certificate_id":"cert_{}","claim":"{claim}","inputs":[{}],"output":{output},
        "policy":{{"policy_id":"{policy}","policy_version":"1.0.0",
        "policy_digest_sha256":"{policy_digest}"}},"revision":{{"revision_id":"rev-7",
        "source_tree_digest_sha256":{},"generation":7}},"checker_version":"1.0.0",
        "producer":"fixture 1.0","coverage":{coverage},"evidence":{evidence}}}"#,
        &hex(claim.as_bytes())[..32],
        inputs.join(","),
        source.write(),
    ))
}

fn coverage(unit: &str, covered: usize, total: usize, population: &str) -> String {
    format!(
        r#"{{"applicability":"applicable","unit":"{unit}","covered":{covered},"total":{total},
        "population_digest":"{population}","population_source":"independent.fixture"}}"#
    )
}

/// Pin an RFC 13 layout to one certificate and replay both.
fn layout(
    name: &'static str,
    mut host: Host,
    mut certificate: Json,
    mut layout: Json,
    pin: LayoutPin,
) -> Fixture {
    let revision = &certificate["revision"];
    layout["revision_id"] = revision["revision_id"].clone();
    layout["generation"] = revision["generation"].clone();
    layout["source_digest_sha256"] = revision["source_tree_digest_sha256"].clone();
    layout["frame_digest_sha256"] = certificate["output"]["digest_sha256"].clone();
    layout["policy_id"] = certificate["policy"]["policy_id"].clone();
    let mut table = certificate["evidence"].clone();
    table.map().retain(|key, _| {
        let own = [
            "kind",
            "mode",
            "table_digest_sha256",
            "minimum_required_bound",
        ];
        !own.contains(&&**key) && !key.starts_with("chosen_")
    });
    let table = table.write();
    certificate["evidence"]["table_digest_sha256"] = hex(table.as_bytes()).as_str().into();
    let operation = match pin {
        LayoutPin::Optimum => "join",
        LayoutPin::Infeasibility => "height_bound",
    };
    host.answer(&question(&certificate, operation), &table);
    let certificate = certificate.write();
    let check = move |x: &str, host: &mut Host, f: &mut Fuel| {
        let mut layout = layout.clone();
        let digest = Json::from(hex(x.as_bytes()).as_str());
        match pin {
            LayoutPin::Optimum => layout["optimum_certificate_digest_sha256"] = digest,
            LayoutPin::Infeasibility => {
                layout["fit_contract"]["fit_outcome"]["infeasibility_certificate_digest_sha256"] =
                    digest;
            }
        }
        verify_layout(layout.write().as_bytes(), x.as_bytes(), pin, host, f)
    };
    let host = Host::freeze(host, &certificate, |x, host| check(x, host, &mut fuel()));
    Fixture {
        name,
        certificate,
        grounded: true,
        check: Box::new(move |x, f| check(x, &mut host.borrow_mut(), f)),
    }
}

const PINS: [(&str, &[u8]); 2] = [
    ("book_source", b"# Manuscript\n"),
    ("layout_frame", b"frame"),
];

fn example(file: &str, line: usize) -> Json {
    Json::parse(file.lines().nth(line).unwrap())
}

fn optimum() -> Fixture {
    let evidence = &example(include_str!("../data/certificate.jsonl"), 2)["evidence"];
    let pages = example(include_str!("../data/layout.jsonl"), 0);
    let count: usize = pages["page_count"].text().parse().unwrap();
    let mut host = Host::default();
    let coverage = coverage("page", count, count, &page_index(&mut host, count));
    let policy = "book.two_table_exact_v1";
    let x = certificate(
        &mut host,
        "layout_optimum",
        &PINS,
        policy,
        &coverage,
        &evidence.write(),
    );
    layout("layout_optimum", host, x, pages, LayoutPin::Optimum)
}

fn too_full() -> Fixture {
    let pages = example(include_str!("../data/layout.jsonl"), 2);
    // The report states an excess of 1966080 scaled points over the page budget.
    let evidence = r#"{"kind":"cost_table_replay","mode":"height_bound_infeasible",
        "table_digest_sha256":"","available_budget":{"num":"1000000","den":"1"},
        "minimum_required_bound":{"num":"2966080","den":"1"},"domain_cases":[
        {"variant_id":"slot_exec_summary:cand_ar_full","min_height":{"num":"5932161","den":"2"}},
        {"variant_id":"slot_exec_summary:cand_ar_concise","min_height":{"num":"2966080","den":"1"}}]}"#;
    let mut host = Host::default();
    let coverage = coverage("page", 4, 4, &page_index(&mut host, 4));
    let policy = "fit.joint_wording_rtl_v1";
    let x = certificate(
        &mut host,
        "layout_too_full",
        &PINS,
        policy,
        &coverage,
        evidence,
    );
    layout("layout_too_full", host, x, pages, LayoutPin::Infeasibility)
}

fn page_index(host: &mut Host, count: usize) -> String {
    let pages: Vec<_> = (1..=count).map(|n| format!("\"page_{n}\"")).collect();
    host.add(format!("[{}]", pages.join(",")).as_bytes()).0
}

/// Pin a file in place of each digest and size in a report.
fn own(report: Json, host: &mut Host, paths: [&str; 2]) -> Json {
    let mut text = report.write();
    let mut sizes = vec![];
    for path in paths {
        let bytes = format!("synthetic {path} file\n");
        let (digest, size) = host.add(bytes.as_bytes());
        let Json::Map(fields) = &report else {
            panic!("a report is an object")
        };
        // A refused input has no output.
        let Some(old) = fields.get(path) else {
            continue;
        };
        text = text.replace(old["digest_sha256"].text(), &digest);
        sizes.push((old["byte_size"].write(), size));
    }
    for (old, new) in sizes {
        for key in ["byte_size", "consumed_bytes"] {
            text = text.replace(&format!("\"{key}\":{old}"), &format!("\"{key}\":{new}"));
        }
    }
    Json::parse(&text)
}

/// The one certificate of a report.
fn sealed(profile: Profile, report: &Json) -> String {
    string(&envelope(profile, report.write().as_bytes(), &mut fuel()).unwrap())
}

/// Store what a fresh reader sees and the report without its certificates.
fn witness(host: &mut Host, report: &Json, question: &Json, facts: &[&str]) {
    let fact = |key: &&str| (key.to_string(), report[*key].clone());
    let facts = Json::Map(facts.iter().map(fact).collect());
    host.answer(question, &facts.write());
    let mut body = report.clone();
    body.map().retain(|key, _| !key.starts_with("certificate"));
    host.add(body.write().as_bytes());
}

/// One example report of an RFC, and the host that can read its sources.
pub fn figure_report(line: usize) -> (Json, Host) {
    let mut host = Host::default();
    let report = example(include_str!("../data/recovered.jsonl"), line);
    let report = own(report, &mut host, ["source", "output"]);
    let facts = [
        "generation",
        "inventory",
        "model",
        "output",
        "page_diff",
        "revision_id",
        "source",
        "source_analysis",
    ];
    let certificate = Json::parse(&sealed(Profile::FigureCover, &report));
    let question = question(&certificate, "report");
    witness(&mut host, &report, &question, &facts);
    host.add(b"\"replay.figure_cover\"");
    (report, host)
}
fn figure() -> Fixture {
    let (report, host) = figure_report(2);
    credited("figure_cover", sealed(Profile::FigureCover, &report), host)
}

pub fn living_report(line: usize) -> (Json, Host) {
    let mut host = Host::default();
    let report = example(include_str!("../data/living.jsonl"), line);
    let facts = [
        "commit",
        "edges",
        "generation",
        "nodes",
        "read_set",
        "reviews",
        "revision_id",
    ];
    host.add(report["read_set"].write().as_bytes());
    host.add(report["commit"].write().as_bytes());
    let certificate = Json::parse(&sealed(Profile::AllDependentsAccounted, &report));
    let question = question(&certificate, "report");
    witness(&mut host, &report, &question, &facts);
    host.add(b"\"living.atomic\"");
    (report, host)
}
fn living() -> Fixture {
    let (report, host) = living_report(0);
    let sealed = sealed(Profile::AllDependentsAccounted, &report);
    credited("all_dependents_accounted", sealed, host)
}

pub fn disarm_report(line: usize) -> (Json, Host) {
    let mut host = Host::default();
    let report = example(include_str!("../data/disarm.jsonl"), line);
    let report = own(report, &mut host, ["input", "output"]);
    let facts = [
        "active_inventory",
        "budget",
        "build",
        "generation",
        "input",
        "isolation",
        "preservation",
        "profile",
        "revision_id",
        "safe_bytes",
        "transcript",
    ];
    host.add(report["profile"]["policy"].write().as_bytes());
    witness(&mut host, &report, &disarm_question(&report), &facts);
    (report, host)
}

/// One question for both claims of a report and for a refusal.
pub fn disarm_question(report: &Json) -> Json {
    let artifact = |role: &str, id: &Json, file: &Json| {
        let mut x = file.clone();
        x["role"] = role.into();
        x["artifact_id"] = id.clone();
        x
    };
    let mut q = Json::parse(
        r#"{"operation":"report","profile":"replay.disarm_report","profile_version":"1.0.0",
        "policy":{"policy_version":"1.0.0"},"revision":{},
        "schema":"weavon.replay_request","schema_version":"1.0"}"#,
    );
    let policy = &report["profile"]["policy"];
    q["policy"]["policy_id"] = policy.clone();
    q["policy"]["policy_digest_sha256"] = hex(policy.write().as_bytes()).as_str().into();
    q["revision"]["generation"] = report["generation"].clone();
    q["revision"]["revision_id"] = report["revision_id"].clone();
    q["revision"]["source_tree_digest_sha256"] = report["input"]["digest_sha256"].clone();
    let source = artifact("source", &report["revision_id"], &report["input"]);
    q["inputs"] = Json::List(vec![source]);
    let candidate = &report["transcript"]["candidate"];
    if candidate.write() != "null" {
        q["output"] = artifact("result", &"candidate".into(), candidate);
    }
    q
}
fn disarmed() -> Vec<Fixture> {
    let fixture = |at: usize, name| {
        let (report, host) = disarm_report(0);
        let sealed = disarm::certificates(report.write().as_bytes(), &mut fuel()).unwrap();
        credited(name, string(&sealed[at]), host)
    };
    vec![fixture(0, "safe_output"), fixture(1, "content_preserved")]
}

/// Claims that rest on one entry for each item of a counted population.
fn ledgers() -> Vec<Fixture> {
    let fixture = |claim: &'static str, unit: &str, kind: &str, items: [&str; 3]| {
        let mut host = Host::default();
        let (population, _) = host.add(format!("[\"{}\"]", items.join("\",\"")).as_bytes());
        let entry = |(at, id): (usize, &&str)| {
            let (disposition, owner) = match at {
                2 => ("residual", "no counterpart in the output"),
                _ => ("covered", "matched"),
            };
            format!(
                r#"{{"disposition":"{disposition}","item_id":"{id}","owner_or_reason":"{owner}"}}"#
            )
        };
        let entries: Vec<_> = items.iter().enumerate().map(entry).collect();
        let entries = format!("[{}]", entries.join(","));
        let evidence = format!(
            r#"{{"kind":"exact_cover_ledger","ledger_digest_sha256":"{}","item_kind":"{kind}",
            "total_items":3,"explained_items":2,"residual_items":1,"inline_complete":true,
            "entries":{entries}}}"#,
            hex(entries.as_bytes())
        );
        let coverage = coverage(unit, 2, 3, &population);
        let pins: [(&str, &[u8]); 2] = [("source", b"source"), ("result", b"result")];
        let policy = "replay.ledger_v1";
        let x = certificate(&mut host, claim, &pins, policy, &coverage, &evidence);
        // The replay of its line breaks needs the layout engine.
        if claim == "inverse_typeset_feasible" {
            return alone(claim, x.write());
        }
        host.answer(&question(&x, "ledger"), &entries);
        credited(claim, x.write(), host)
    };
    vec![
        fixture(
            "no_norm_clash",
            "context_class",
            "context_class",
            ["ctx_1", "ctx_2", "ctx_3"],
        ),
        fixture(
            "merge_conserves_edits",
            "edit",
            "edit_op",
            ["edit_1", "edit_2", "edit_3"],
        ),
        fixture(
            "tex_dual_output_aligned",
            "formula",
            "tex_meaning_token",
            ["f_1", "f_2", "f_3"],
        ),
        fixture(
            "inverse_typeset_feasible",
            "atom",
            "page_atom",
            ["p1/a", "p1/b", "p1/c"],
        ),
    ]
}

/// Claims whose detached artifact belongs to a different checker.
fn bindings() -> Vec<Fixture> {
    let redaction: [(&str, &[u8]); 2] = [
        ("commitment_root", b"root"),
        ("disclosed_pdf", b"%PDF-1.7 disclosed"),
    ];
    let profile: [(&str, &[u8]); 2] = [("source", b"source"), ("result", b"%PDF-2.0 archive")];
    let fixture = |claim, unit, schema, pins: [(&str, &[u8]); 2]| {
        let artifact = b"detached artifact";
        let label = |(role, bytes): &(&str, &[u8])| {
            format!(r#"{{"label":"{role}","digest_sha256":"{}"}}"#, hex(bytes))
        };
        let evidence = format!(
            r#"{{"kind":"digest_binding","artifact_schema":"{schema}",
            "artifact_digest_sha256":"{}","artifact_bytes":{},"proof_profile":"replay.detached_v1",
            "bound_digests":[{},{}]}}"#,
            hex(artifact),
            artifact.len(),
            label(&pins[0]),
            label(&pins[1]),
        );
        let coverage = coverage(unit, 4, 4, &hex(b"population"));
        let host = &mut Host::default();
        let x = certificate(
            host,
            claim,
            &pins,
            "replay.detached_v1",
            &coverage,
            &evidence,
        );
        alone(claim, x.write())
    };
    vec![
        fixture("faithful_redaction", "word", "weavon.disclosure", redaction),
        fixture(
            "pdf_profile_conformance",
            "rule",
            "weavon.pdf_profile",
            profile,
        ),
    ]
}

const SHOWN: &str = r#"[{"code":"41","occurrence_id":"p1.t1.g1","text":"A"},{"code":"42","occurrence_id":"p1.t1.g2","text":"A"},{"code":"43","occurrence_id":"p1.t1.g3","text":"C"}]"#;
const LIMITS: &str = r#"{"discrepancy":{"distance":400,"family":200,"margin":200,"next":100,"rival":100},"support":{"distance":100,"margin":200}}"#;

/// Each outline of `tools/glyph_distance.py`, by name. A drawn one has its distances.
pub fn outlines() -> BTreeMap<String, Json> {
    let rows = include_str!("../data/glyph.jsonl").lines().map(Json::parse);
    rows.map(|x| (x["name"].text().into(), x)).collect()
}
/// Store each outline, which a grounded replay draws again.
pub fn add_outlines(host: &mut Host) {
    for x in outlines().values() {
        host.add(x["outline"].write().as_bytes());
    }
}
fn outline(name: &str) -> String {
    hex(outlines()[name]["outline"].write().as_bytes())
}

/// The source, the shown text, the references and the limits.
pub fn glyph_files() -> [(&'static str, String); 4] {
    let reference = |family: &str, text: &str| {
        let id = format!("{family}.{text}");
        format!(
            r#"{{"class":"{text}","family":"{family}","outline_sha256":"{}","reference_id":"{id}","text":"{text}"}}"#,
            outline(&id)
        )
    };
    let references: Vec<_> = ["mono", "serif"]
        .iter()
        .flat_map(|family| ["A", "B", "C"].map(|text| reference(family, text)))
        .collect();
    [
        ("source_pdf", "%PDF-1.7 glyphs".into()),
        ("text_show_inventory", SHOWN.into()),
        ("references", format!("[{}]", references.join(","))),
        ("normalization", LIMITS.into()),
    ]
}

/// One glyph matches its text, one is a clear mismatch and one has no program.
pub fn glyph_evidence() -> Json {
    let files = glyph_files();
    let pin = |x: &(&str, String)| format!("\"{}\":\"{}\"", x.0, hex(x.1.as_bytes()));
    let pins: Vec<_> = files.iter().map(pin).collect();
    let shape = |name: &str| {
        let distances = outlines()[name]["distances"].clone();
        let all: Vec<_> = distances.clone().map().values().map(Json::write).collect();
        let (distances, outline) = (all.join(","), outline(name));
        format!(r#"{{"distances":[{distances}],"outline_sha256":"{outline}"}}"#)
    };
    Json::parse(&format!(
        r#"{{"schema":"weavon.glyph_evidence","schema_version":"1.0",{},"glyphs":[{},{}],
        "occurrences":[{{"occurrence_id":"p1.t1.g1","glyph":0}},
        {{"occurrence_id":"p1.t1.g2","glyph":1}},
        {{"occurrence_id":"p1.t1.g3","unavailable":"type3_font"}}]}}"#,
        pins.join(","),
        shape("drawn.A"),
        shape("drawn.B"),
    ))
}

/// Pin any evidence bytes with the given counts. The host reads the document itself,
/// and [`add_outlines`] gives it the outlines.
pub fn glyph_certificate(evidence: &str, (covered, total): (u64, u64)) -> (String, Host) {
    let mut host = Host::default();
    let files = glyph_files();
    let mut pins: Vec<_> = files.iter().map(|x| (x.0, x.1.as_bytes())).collect();
    pins.push(("glyph_evidence", evidence.as_bytes()));
    let label = |(role, bytes): &(&str, &[u8])| {
        format!(r#"{{"label":"{role}","digest_sha256":"{}"}}"#, hex(bytes))
    };
    let labels: Vec<_> = pins.iter().map(label).collect();
    let binding = format!(
        r#"{{"kind":"digest_binding","artifact_schema":"weavon.glyph_evidence",
        "artifact_digest_sha256":"{}","artifact_bytes":{},"proof_profile":"pdf.glyph-v1",
        "bound_digests":[{}]}}"#,
        hex(evidence.as_bytes()),
        evidence.len(),
        labels.join(",")
    );
    let coverage = coverage(
        "glyph",
        covered as usize,
        total as usize,
        &hex(SHOWN.as_bytes()),
    )
    .replace("independent.fixture", "text_show_inventory");
    let claim = "glyph_mapping_evidence";
    let policy = "pdf.glyph_policy_v1";
    let mut x = certificate(&mut host, claim, &pins, policy, &coverage, &binding);
    x["schema_version"] = "1.1".into();
    let shown = format!(
        r#"[{{"occurrence_id":"p1.t1.g1","outline_sha256":"{}"}},{{"occurrence_id":"p1.t1.g2","outline_sha256":"{}"}},{{"occurrence_id":"p1.t1.g3","unavailable":"type3_font"}}]"#,
        outline("drawn.A"),
        outline("drawn.B"),
    );
    host.answer(&question(&x, "glyph"), &shown);
    (x.write(), host)
}

fn glyph() -> Fixture {
    let (certificate, mut host) = glyph_certificate(&glyph_evidence().write(), (2, 3));
    add_outlines(&mut host);
    credited("glyph_mapping_evidence", certificate, host)
}
