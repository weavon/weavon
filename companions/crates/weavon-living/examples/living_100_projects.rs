pub mod shared;
#[path = "shared/witness.rs"]
mod witness;
use shared::*;
use std::{
    collections::BTreeSet,
    fs,
    path::{Component, Path},
    time::Instant,
};
use weavon_base::json::{JsonKind, JsonRef, JsonValue};
use weavon_living::*;
use weavon_opc_kernel::opc::Package;

fn string<'a>(row: JsonRef<'a>, key: &str) -> Result<&'a str> {
    match row.get(key).ok_or(Error::MissingEvidence)?.kind() {
        JsonKind::String(s) => Ok(s),
        _ => Err(Error::Invalid),
    }
}
fn pairs(path: &Path, f: &mut Fuel) -> Result<Vec<Pair>> {
    let raw = fs::read(path).map_err(|_| Error::MissingEvidence)?;
    if Sha256::digest(&raw).to_string()
        != "aa870aa38fd1dbd9540c994178cf4379fb720b5d6e403c9889720344eed494a2"
    {
        return Err(Error::Reanalyze);
    }
    let pages = std::env::args_os().nth(2);
    let doc = JsonValue::parse_bytes(&raw, f).map_err(|_| Error::Invalid)?;
    let root = doc.root();
    let dev = root
        .get("shipping_verified")
        .and_then(|v| v.get("dev"))
        .ok_or(Error::Invalid)?;
    let JsonKind::Array(count) = dev.kind() else {
        return Err(Error::Invalid);
    };
    let mut eligible = BTreeSet::new();
    for i in 0..count {
        if let Some(JsonKind::String(key)) = dev.element(i).map(JsonRef::kind) {
            eligible.insert(key);
        }
    }
    let list = root.get("office_pairs").ok_or(Error::Invalid)?;
    let JsonKind::Object(count) = list.kind() else {
        return Err(Error::Invalid);
    };
    let mut pairs = Vec::new();
    let mut hashes = BTreeSet::new();
    for i in 0..count {
        let (_, entry) = list.field(i).ok_or(Error::Invalid)?;
        if entry.get("eligible").map(JsonRef::kind) != Some(JsonKind::Bool(true))
            || string(entry, "seal")? != "dev"
        {
            continue;
        }
        let mut load = |ext: &str| -> Result<Vec<u8>> {
            let id = string(entry, ext)?;
            if !eligible.contains(id) {
                return Err(Error::MissingEvidence);
            }
            let meta = root
                .get("files")
                .and_then(|v| v.get(id))
                .ok_or(Error::Invalid)?;
            if string(meta, "seal")? != "dev"
                || string(meta, "split")? != "dev"
                || string(meta, "status")? != "ACTIVE"
                || string(meta, "licence")? != "US-Gov-Public-Domain"
                || string(meta, "format")? != format!(".{ext}")
                || meta.get("pair_match").map(JsonRef::kind) != Some(JsonKind::Bool(true))
            {
                return Err(Error::MissingEvidence);
            }
            let (prefix, tail) = id.split_once('/').ok_or(Error::Invalid)?;
            let mut file =
                Path::new(string(root.get("roots").ok_or(Error::Invalid)?, prefix)?).to_owned();
            for part in Path::new(tail).components() {
                let Component::Normal(name) = part else {
                    return Err(Error::Invalid);
                };
                file.push(name);
                if file.is_symlink() {
                    return Err(Error::Alias);
                }
            }
            let bytes = fs::read(file).map_err(|_| Error::MissingEvidence)?;
            f.step(bytes.len())?;
            f.reserve(bytes.len())?;
            let digest = Sha256::digest(&bytes);
            if digest.to_string() != string(meta, "sha256")? || !hashes.insert(digest) {
                return Err(Error::Reanalyze);
            }
            Ok(bytes)
        };
        let xlsx = load("xlsx")?;
        let pdf = load("pdf")?;
        let book = Package::open(&xlsx, &mut weavon_office_io::session(f))?;
        let workbook = book
            .part("xl/workbook.xml")
            .ok_or(Error::MissingEvidence)?
            .read(&mut weavon_office_io::session(f))?;
        if workbook.xml(f)?.nodes().is_empty() || !pdf.starts_with(b"%PDF-") {
            return Err(Error::Invalid);
        }
        let witness = match &pages {
            None => None,
            Some(dir) => {
                let text =
                    fs::read_to_string(Path::new(dir).join(Sha256::digest(&pdf).to_string()))
                        .map_err(|_| Error::MissingEvidence)?;
                Some(witness::find(&book, &text, f)?.ok_or(Error::MissingEvidence)?)
            }
        };
        pairs.push(Pair {
            workbook: xlsx,
            source_pdf: pdf,
            witness,
        });
    }
    if pairs.len() != 10 {
        return Err(Error::MissingEvidence);
    }
    Ok(pairs)
}

fn main() -> Result<()> {
    let start = Instant::now();
    let mut setup = budget();
    let mut actual = match std::env::args_os().nth(1) {
        Some(path) => pairs(Path::new(&path), &mut setup)?,
        None => Vec::new(),
    };
    let real = actual.len();
    let observed = actual.iter().filter(|p| p.witness.is_some()).count();
    let loaded = start.elapsed();
    let (mut published, mut refused, mut rolled_back) = (0, 0, 0);
    let (mut steps, mut bytes) = (0u64, 0u64);
    let (mut false_publications, mut stale_derived) = (0, 0);
    let mut traces = BTreeSet::new();
    for i in 0..100 {
        let mut f = budget();
        let case = CASES[i % CASES.len()];
        let (record, expected, current) = exercise(case, i, actual.pop(), &mut f)?;
        if record.commit.outcome == Outcome::Published && record.commit.outcome != expected {
            false_publications += 1;
        } else if record.commit.outcome != expected {
            return Err(Error::Readback);
        }
        if !current {
            stale_derived += 1;
        }
        if !traces.insert(Sha256::digest(&record.wire)) {
            return Err(Error::Alias);
        }
        match record.commit.outcome {
            Outcome::Published => published += 1,
            Outcome::Refused(_) => refused += 1,
            Outcome::StageFailure { .. } | Outcome::SwapFailure => rolled_back += 1,
            Outcome::Unchanged => return Err(Error::Invalid),
        }
        steps += (budget().steps_left() - f.steps_left()) as u64;
        bytes += (budget().bytes_left() - f.bytes_left()) as u64;
    }
    assert_eq!(published + refused + rolled_back, 100);
    assert!(actual.is_empty());
    println!(
        "projects={} dev_pairs={real} matching_values={observed} published={published} refused={refused} rolled_back={rolled_back} false_publications={false_publications} stale_derived={stale_derived}",
        traces.len()
    );
    println!(
        "fuel_steps={steps} fuel_bytes={bytes} setup_steps={} setup_bytes={} setup_us={} elapsed_us={}",
        budget().steps_left() - setup.steps_left(),
        budget().bytes_left() - setup.bytes_left(),
        loaded.as_micros(),
        start.elapsed().as_micros()
    );
    if false_publications != 0 || stale_derived != 0 {
        return Err(Error::Readback);
    }
    Ok(())
}
