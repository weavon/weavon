#[path = "../fixtures/article.rs"]
mod article;
#[path = "../fixtures/page.rs"]
mod page;
#[path = "../fixtures/paper.rs"]
mod paper;
use std::{env, fs, path::PathBuf};
use weavon_tex_semantic::{Fuel, alignment::Pair, tap::Converged};

/// The files that a host publishes for one document.
fn files(name: &str, run: &Converged, pair: &Pair, f: &mut Fuel) -> Vec<(String, Vec<u8>)> {
    let map = &pair.projection.map;
    let named = [
        ("pdf", run.pdf().to_vec()),
        ("html", pair.projection.html.clone().into_bytes()),
        ("map", map.bytes(f).unwrap()),
        ("mathml", pair.projection.catalog_bytes(f).unwrap()),
        ("placements", map.placement_bytes(f).unwrap()),
        ("owners", pair.owner_inventory.clone()),
        ("words.json", pair.words.clone()),
        ("formulas.json", pair.formulas.clone()),
    ]
    .map(|(kind, bytes)| (format!("{name}.{kind}"), bytes));
    let evidence = pair.evidence(f).unwrap();
    let evidence = evidence.into_iter().map(|file| {
        let extension = if file.role == "page_diff" {
            ".json"
        } else {
            ""
        };
        let name = format!("{name}.{}.{}{extension}", file.role, file.id);
        (name, file.bytes)
    });
    named.into_iter().chain(evidence).collect()
}

fn main() {
    let dir = PathBuf::from(env::args_os().nth(1).expect("output directory"));
    fs::create_dir_all(dir.join("figures")).unwrap();
    let f = &mut article::fuel();
    let (run, _, pair) = article::pair(true, f).unwrap();
    let mut all = files("article", &run, &pair, f);
    let (_, _, empty) = article::pair(false, f).unwrap();
    all.push(("empty.formulas.json".into(), empty.formulas));
    let (run, _, pair) = paper::pair(f).unwrap();
    all.extend(files("paper", &run, &pair, f));
    for (name, bytes) in [article::IMAGE, paper::DOT] {
        all.push((name.into(), bytes.to_vec()));
    }
    for (name, bytes) in all {
        fs::write(dir.join(name), bytes).unwrap();
    }
}
