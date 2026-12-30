use super::*;
use weavon_base::BoundedBuf;
use weavon_proof_check::{self as proof, coverage, wire::CheckerResult};

/// Has only the published files and its own reading of the published HTML.
struct Verifier {
    files: Vec<EvidenceFile>,
    observed: String,
}

impl Verifier {
    fn new(pair: &Pair, unit: &str) -> Self {
        let html = &pair.projection.html;
        let open = if unit == "word" {
            "<span id=\"t"
        } else {
            "<math id=\"t"
        };
        let ids = html.split(open).skip(1);
        let ids = ids.map(|part| part.split_once('"').unwrap().0.parse::<u64>().unwrap());
        let mut entries: Vec<_> = ids.collect();
        let population = if unit == "word" {
            &pair.word_population
        } else {
            &pair.formula_population
        };
        let population = std::str::from_utf8(population).unwrap();
        let place = |id: &u64| population.find(&format!("\"{unit}-{id}\""));
        entries.sort_by_key(place);
        let entries: Vec<_> = entries
            .iter()
            .map(|id| {
                format!("{{\"disposition\":\"covered\",\"item_id\":\"{unit}-{id}\",\"owner_or_reason\":\"t{id}\"}}")
            })
            .collect();
        Self {
            files: pair.evidence(&mut fuel()).unwrap(),
            observed: format!("[{}]", entries.join(",")),
        }
    }
}

fn buffer(bytes: &[u8], f: &mut Fuel) -> proof::R<BoundedBuf> {
    let mut out = BoundedBuf::new();
    out.extend_from_slice(bytes, f)?;
    Ok(out)
}

impl proof::Pins for Verifier {
    fn load(
        &mut self,
        role: &str,
        id: &str,
        digest: Digest32,
        f: &mut Fuel,
    ) -> proof::R<BoundedBuf> {
        let named = |file: &&EvidenceFile| (file.role, file.id) == (role, id);
        let file = self
            .files
            .iter()
            .find(named)
            .ok_or(proof::Error::Evidence)?;
        if Sha256::digest(&file.bytes) != digest {
            return Err(proof::Error::Mismatch);
        }
        buffer(&file.bytes, f)
    }
    fn observe(&mut self, _: &str, _: Digest32, f: &mut Fuel) -> proof::R<BoundedBuf> {
        buffer(self.observed.as_bytes(), f)
    }
}

#[test]
fn f10_the_published_files_are_necessary_and_sufficient() {
    let (_, _, pair) = paper::pair(&mut fuel()).unwrap();
    for (certificate, unit) in [(&pair.words, "word"), (&pair.formulas, "formula")] {
        let credit = |v: &mut Verifier| coverage::credit(certificate, v, &mut fuel());
        let mut verifier = Verifier::new(&pair, unit);
        assert_eq!(credit(&mut verifier), Ok(CheckerResult::Verified), "{unit}");
        verifier.observed = verifier.observed.replacen("\"t", "\"u", 1);
        assert!(credit(&mut verifier).is_err());
        let used = [
            "execution",
            "page_diff",
            "result",
            "policy",
            "source_tree",
            "population",
        ];
        for role in used {
            let mut without = Verifier::new(&pair, unit);
            without.files.retain(|file| file.role != role);
            assert!(credit(&mut without).is_err(), "{role} is not necessary");
            let mut changed = Verifier::new(&pair, unit);
            let files = changed.files.iter_mut().filter(|file| file.role == role);
            files.for_each(|file| file.bytes.push(b' '));
            assert!(credit(&mut changed).is_err(), "{role} is not pinned");
        }
    }
    let manifest = &pair.manifest;
    for (pin, bytes) in [
        (&manifest.execution, &pair.execution[..]),
        (&manifest.sources, &pair.sources),
        (&manifest.policy, POLICY),
        (&manifest.images[paper::DOT.0], paper::DOT.1),
    ] {
        assert_eq!(
            (pin.byte_size, pin.digest),
            (bytes.len() as u64, Sha256::digest(bytes))
        );
    }
}

#[test]
fn f10_the_source_tree_is_the_digest_of_the_sources() {
    let certificate = |clock: i64, source: &str| {
        let mut job = job();
        job.clock = clock;
        job.files.insert("article.tex".into(), source.into());
        let events = [DOC, Word(3, "Body", O), END];
        let marks = [text(3, 0, 72., "Body")];
        let mut host = Host {
            events: &events,
            marks: &marks,
            writes: Files::new(),
        };
        let f = &mut fuel();
        let run = converge_job(&job, &mut host, f).unwrap();
        let off = tap_off(&job, &run, &mut host, f).unwrap();
        let pair = publish(&run, OPTIONS, &off, &mut FixtureReader, f).unwrap();
        (pair.manifest.sources.digest, pair.manifest.execution.digest)
    };
    let first = certificate(0, "one source");
    let later = certificate(1, "one source");
    let edited = certificate(0, "two source");
    assert_eq!(first.0, later.0);
    assert_ne!(first.1, later.1);
    assert_ne!(first.0, edited.0);
}

#[test]
fn f11_each_origin_names_a_pinned_file_and_whole_characters() {
    let (run, _, pair) = paper::pair(&mut fuel()).unwrap();
    let map = &pair.projection.map;
    let word = &map.tokens[&35];
    let source = &map.sources.files[&word.origins[0].file];
    let generated = &run.auxiliary().files["paper.bbl"];
    assert_eq!(source.path, "paper.bbl");
    assert_eq!(source.digest, Sha256::digest(generated.as_bytes()));
    let cited = word.origins[0].lo as usize..word.origins[0].hi as usize;
    assert_eq!(&generated[cited], "Lovelace");
    let operator = &map.tokens[&32].origins[0];
    let frame = &map.sources.frames[operator.caller.unwrap() as usize];
    let package = &map.sources.files[&frame.definition.file];
    let member = &paper::job().resources.members["mathtools.sty"];
    assert_eq!(
        (package.path.as_str(), package.digest),
        ("mathtools.sty", member.digest)
    );
    for o in [Origin { file: 9, ..O }, Origin { lo: 2, hi: 3, ..O }] {
        let events = [DOC, Word(3, "é", o), END];
        let marks = [text(3, 0, 72., "e")];
        assert_eq!(outcome(&events, &marks), Err(Error::Origin), "{o:?}");
    }
}

#[test]
fn f12_a_reference_pass_belongs_to_one_job_and_one_state() {
    let events = [DOC, Word(3, "Body", O), END];
    let marks = [text(3, 0, 72., "Body")];
    let mut host = Host {
        events: &events,
        marks: &marks,
        writes: Files::new(),
    };
    let f = &mut fuel();
    let run = converge_job(&job(), &mut host, f).unwrap();
    let mut later = job();
    later.clock = 1;
    let other = converge_job(&later, &mut host, f).unwrap();
    let off = tap_off(&later, &other, &mut host, f).unwrap();
    assert_eq!(off.pdf(), run.pdf());
    assert_eq!(
        publish(&run, OPTIONS, &off, &mut FixtureReader, f).unwrap_err(),
        Error::Drift
    );
    assert_eq!(
        tap_off(&later, &run, &mut host, f).unwrap_err(),
        Error::Drift
    );
    host.writes = files(&[("article.toc", "moved")]);
    assert_eq!(
        tap_off(&job(), &run, &mut host, f).unwrap_err(),
        Error::Drift
    );
}
