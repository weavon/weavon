#[path = "../tests/common/mod.rs"]
pub mod common;
use common::*;
use std::{env, fs, path::PathBuf};
use weavon_layout_fit::*;

fn main() {
    let root = env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| env::temp_dir().join("fit-fixtures"));
    fs::create_dir_all(&root).unwrap();
    let mut count = 0;
    let mut certs = 0;
    for language in [Language::En, Language::De, Language::Ja, Language::Ar] {
        for target in [2, 1] {
            let i = spread(language, target, 2);
            let d = Domain::default();
            let start = std::time::Instant::now();
            let result = run(&i, &d).unwrap();
            let elapsed_ms = start.elapsed().as_secs_f64() * 1000.;
            let timed = result.emit_layout(elapsed_ms, &mut fuel()).unwrap();
            let kind = if target == 1 { "too_full" } else { "feasible" };
            let base = format!("{}-{kind}", language.tag());
            let write = |key: &str, bytes: &[u8]| {
                let path = root.join(format!("{base}.{key}"));
                fs::write(&path, bytes).unwrap();
                fs::read(path).unwrap()
            };
            let json = |key: &str, s: &str| String::from_utf8(write(key, s.as_bytes())).unwrap();
            let layout = json("layout.json", &timed);
            let optimum = json("optimum.json", result.optimum());
            let full = result.infeasibility().map(|s| json("infeasible.json", s));
            assert_eq!(full.is_some(), target == 1);
            certs += 1 + usize::from(full.is_some());
            let frame = result.frame();
            let table = write("table.bin", &frame.domain_bytes(&mut fuel()).unwrap());
            let source = write("source.bin", &i.source);
            let raw = write("frame.bin", &frame.bytes);
            let files = Detached {
                source: &source,
                frame: &raw,
                table: &table,
                layout: &layout,
                optimum: &optimum,
                infeasibility: full.as_deref(),
            };
            let inv = measure_domain(
                &i,
                &d,
                &mut Font,
                &mut labels(&mut Font, language),
                &mut fuel(),
            )
            .unwrap();
            replay_detached(&inv, files, &mut fuel()).unwrap();
            println!(
                "{} pages={} tuples={} replay=verified",
                base,
                frame.pages.len(),
                frame.rows.len()
            );
            count += 1;
        }
    }
    assert_eq!((count, certs), (8, 12));
    println!("layouts={count} certificates={certs} errors=0");
}
