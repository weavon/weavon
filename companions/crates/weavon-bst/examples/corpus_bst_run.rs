use std::fmt::Write;
use std::path::Path;
use std::time::{Duration, Instant};
use std::{env, fs, process};
use weavon_base::hash::Sha256;
use weavon_base::json::{JsonKind, JsonRef, JsonValue};
use weavon_bst::{Fuel, StandardStyle, parse_aux};

type Result<T> = std::result::Result<T, String>;

const FILES: [(&str, &str, usize); 2] = [
    (
        "env/inbo-packages.bib",
        "798ea45e8cc981eee6b557c107a87bce76522256d0449d669ef9f9183c085c9a",
        6,
    ),
    (
        "env/inbo-reproducible-research.bib",
        "012d0b06694e0493c804a05dd90b37c5e3b111818a9c7c97c8c6ebead8b3cdd9",
        55,
    ),
];

fn string<'a>(obj: JsonRef<'a>, key: &str) -> Result<&'a str> {
    match obj.get(key).map(JsonRef::kind) {
        Some(JsonKind::String(s)) => Ok(s),
        _ => Err(format!("missing {key}")),
    }
}

fn inputs(manifest: &Path) -> Result<Vec<(&'static str, String, usize)>> {
    let raw = fs::read(manifest).map_err(|e| e.to_string())?;
    let tree = JsonValue::parse_bytes(&raw, &mut Fuel::new(256 << 20, 512 << 20, 128))
        .map_err(|e| format!("{e:?}"))?;
    let root = tree.root();
    let verified = root
        .get("shipping_verified")
        .ok_or("missing verified inputs")?;
    let files = root.get("files").ok_or("missing file table")?;
    let dir = Path::new(string(root.get("roots").ok_or("missing roots")?, "env")?);
    let mut inputs = Vec::new();
    for (key, pin, count) in FILES {
        let record = files.get(key).ok_or(key)?;
        let split = string(record, "split")?;
        let list = verified.get(split).ok_or(split)?;
        let JsonKind::Array(n) = list.kind() else {
            return Err("bad split".into());
        };
        if !(0..n).any(
            |i| matches!(list.element(i).map(JsonRef::kind),Some(JsonKind::String(s)) if s==key),
        ) || !matches!(string(record, "licence")?, "CC-BY-4.0" | "CC0-1.0")
            || string(record, "status")? != "ACTIVE"
            || string(record, "sha256")? != pin
            || string(record, "format")? != ".bib"
        {
            return Err(format!("unverified {key}"));
        }
        let path = dir.join(key.strip_prefix("env/").ok_or(key)?);
        if !fs::symlink_metadata(&path)
            .map_err(|e| e.to_string())?
            .is_file()
        {
            return Err(key.into());
        }
        let bytes = fs::read(path).map_err(|e| e.to_string())?;
        if Sha256::digest(&bytes).to_string() != pin {
            return Err(format!("changed {key}"));
        }
        inputs.push((
            key,
            String::from_utf8(bytes).map_err(|e| e.to_string())?,
            count,
        ));
    }
    let mut stress = String::new();
    for i in 0..500 {
        writeln!(stress,r"@article{{k{i},author={{Anna Smith{i} and Jean-Paul de Bell}},title={{Case {i} in {{VM}} Design}},year={},month=mar,journal={{Science}},volume={i},pages={{17-21}}}}",1980+i%45).map_err(|e|e.to_string())?;
    }
    inputs.push(("stress", stress, 500));
    Ok(inputs)
}

#[derive(Default, PartialEq, Eq, Debug)]
struct Stats {
    entries: usize,
    bytes: usize,
    steps: usize,
    output: usize,
    digest: String,
}

fn run(data: &[(&str, String, usize)], verbose: bool) -> Result<(Duration, Stats)> {
    let mut stats = Stats::default();
    let mut elapsed = Duration::ZERO;
    let mut hash = Sha256::new();
    for (file, source, n) in data {
        for style in [
            StandardStyle::Plain,
            StandardStyle::Unsrt,
            StandardStyle::Alpha,
            StandardStyle::Abbrv,
        ] {
            let mut fuel = Fuel::new(128 << 20, 512 << 20, 128);
            let start = Instant::now();
            let aux = parse_aux(r"\citation{*}", &mut fuel).map_err(|e| format!("{e:?}"))?;
            let out = style
                .render(&aux, source, &mut fuel)
                .map_err(|e| format!("{file} {style:?} {e:?}"))?;
            elapsed += start.elapsed();
            if out.entries != *n
                || out.bbl.matches("\\bibitem").count() != *n
                || !out.bbl.ends_with("\\end{thebibliography}\n")
                || !out.warnings.is_empty()
                || fuel.depth() != 0
            {
                return Err(format!(
                    "{file} {style:?} expected {n}, got {} with {} warnings",
                    out.entries,
                    out.warnings.len()
                ));
            }
            let bytes = (128 << 20) - fuel.bytes_left();
            let steps = (512 << 20) - fuel.steps_left();
            stats.entries += n;
            stats.bytes += bytes;
            stats.steps += steps;
            stats.output += out.bbl.len();
            hash.update(out.bbl.as_bytes());
            if verbose {
                println!(
                    "{file} {style:?} entries={n} bbl={} fuel_bytes={bytes} fuel_steps={steps} sha256={}",
                    out.bbl.len(),
                    Sha256::digest(out.bbl.as_bytes())
                );
            }
        }
    }
    stats.digest = hash.finalize().to_string();
    Ok((elapsed, stats))
}

fn measure(path: &Path) -> Result<()> {
    let data = inputs(path)?;
    let (_, reference) = run(&data, true)?;
    if env::args().nth(2).as_deref() == Some("--profile") {
        for _ in 0..40 {
            if run(&data, false)?.1 != reference {
                return Err("profile mismatch".into());
            }
        }
        return Ok(());
    }
    let mut times = [Duration::ZERO; 5];
    for (i, t) in times.iter_mut().enumerate() {
        let (elapsed, stats) = run(&data, false)?;
        if stats != reference {
            return Err(format!("nonrepeatable run {}", i + 1));
        }
        println!("run={} wall_us={}", i + 1, elapsed.as_micros());
        *t = elapsed;
    }
    times.sort_unstable();
    println!(
        "median_us={} range_us={}..{} errors=0 {reference:?}",
        times[2].as_micros(),
        times[0].as_micros(),
        times[4].as_micros()
    );
    Ok(())
}

fn main() -> Result<()> {
    let path = env::args_os().nth(1).ok_or("supply the corpus manifest")?;
    if cfg!(target_os = "macos") && env::args_os().nth(2).is_none() {
        let status = process::Command::new("/usr/bin/time")
            .arg("-l")
            .arg(env::current_exe().map_err(|e| e.to_string())?)
            .arg(&path)
            .arg("--timed")
            .status()
            .map_err(|e| e.to_string())?;
        if !status.success() {
            return Err(status.to_string());
        }
        Ok(())
    } else {
        measure(Path::new(&path))
    }
}
