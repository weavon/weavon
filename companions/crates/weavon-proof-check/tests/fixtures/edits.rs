//! Altered copies of a JSON text.

use super::{VERDICTS, json::Json};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq)]
enum Part {
    Key(String),
    At(usize),
}

/// Every node of a tree, from the root down.
fn paths(tree: &Json) -> Vec<Vec<Part>> {
    let mut all = vec![vec![]];
    let mut at = 0;
    while at < all.len() {
        let here = all[at].clone();
        let children: Vec<Part> = match find(&mut tree.clone(), &here) {
            Json::Map(all) => all.keys().cloned().map(Part::Key).collect(),
            Json::List(all) => (0..all.len()).map(Part::At).collect(),
            _ => vec![],
        };
        all.extend(children.into_iter().map(|x| [&here[..], &[x]].concat()));
        at += 1;
    }
    all
}

fn find<'a>(tree: &'a mut Json, path: &[Part]) -> &'a mut Json {
    path.iter().fold(tree, |node, part| match part {
        Part::Key(key) => &mut node[key.as_str()],
        Part::At(at) => &mut node[*at],
    })
}

/// A path without array positions.
fn name(path: &[Part]) -> String {
    let keys = path.iter().filter_map(|x| match x {
        Part::Key(key) => Some(key.as_str()),
        Part::At(_) => None,
    });
    keys.collect::<Vec<_>>().join(".")
}

/// The label, the edited field and the complete text of each edit.
pub type Edits = Vec<(&'static str, String, String)>;

/// Edits that leave no valid RFC 7 shape.
pub fn broken_shapes(text: &str) -> Edits {
    let tree = Json::parse(text);
    let no_core = tree["claim"].text() == "norm_impossible";
    let mut out = vec![];
    for path in paths(&tree) {
        let mut push = |label, edit: &dyn Fn(&mut Json)| {
            let mut copy = tree.clone();
            edit(find(&mut copy, &path));
            out.push((label, name(&path), copy.write()));
        };
        match find(&mut tree.clone(), &path) {
            Json::Map(fields) => {
                for key in VERDICTS {
                    push("verdict key", &|x| x[key] = Json::Raw("true".into()));
                }
                push("unknown key", &|x| x["note"] = "looks fine".into());
                for key in fields.keys() {
                    let optional = [
                        "strict",
                        "derived_strict",
                        "generation",
                        "page_diff_digest_sha256",
                        "least_outside_window",
                    ];
                    let core = key == "core_ids" || key == "witness_timeline";
                    if !(optional.contains(&&**key) || core && no_core) {
                        push("missing field", &|x| drop(x.map().remove(key)));
                    }
                }
            }
            Json::Text(_) => {
                push("wrong type", &|x| *x = Json::from(1));
                push("wrong type", &|x| *x = Json::Raw("null".into()));
                push("empty text", &|x| *x = "".into());
                let id = name(&path);
                let free = ["producer", "population_source", "owner_or_reason", "event"];
                if !free.iter().any(|x| id.ends_with(x)) {
                    push("trailing newline", &|x| {
                        *x = (x.text().to_owned() + "\n").as_str().into()
                    });
                    push("leading space", &|x| {
                        *x = format!(" {}", x.text()).as_str().into()
                    });
                }
            }
            Json::Raw(_) => {
                push("wrong type", &|x| *x = x.text().to_owned().as_str().into());
                push("wrong type", &|x| *x = Json::List(vec![]));
                push("not a JSON number", &|x| *x = Json::Raw("NaN".into()));
                push("not a JSON number", &|x| *x = Json::Raw("Infinity".into()));
                push("fraction", &|x| *x = Json::Raw("1.5".into()));
                push("negative", &|x| *x = Json::from(-1));
                push("too wide", &|x| {
                    *x = Json::Raw("18446744073709551616".into())
                });
            }
            Json::List(_) => push("wrong type", &|x| *x = Json::Map(BTreeMap::new())),
        }
        let digest = |s: &str| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit());
        let key = path.last();
        if let Json::Text(s) = find(&mut tree.clone(), &path) {
            if digest(s) {
                push("digest form", &|x| {
                    *x = x.text()[1..].to_owned().as_str().into()
                });
                push("digest form", &|x| *x = "A".repeat(64).as_str().into());
            }
            if key == Some(&Part::Key("num".into())) || key == Some(&Part::Key("den".into())) {
                for bad in ["-0", "01", "+1", "1.0", "1e3", "٣", "0x1"] {
                    push("number form", &|x| *x = bad.into());
                }
                // One more than the largest i128.
                let wide = "170141183460469231731687303715884105728";
                push("number form", &|x| *x = wide.into());
            }
            if key == Some(&Part::Key("den".into())) {
                push("denominator", &|x| *x = "0".into());
                push("denominator", &|x| *x = "-1".into());
            }
        }
    }
    let mut push = |label, text: String| out.push((label, String::new(), text));
    push(
        "duplicate key",
        text.replacen('{', "{\"claim\":\"norm_clash\",", 1),
    );
    push("trailing data", text.to_owned() + "{}");
    push("trailing comma", text.replacen("\"}", "\",}", 1));
    push("truncated", text[..text.len() - 1].into());
    out
}

/// Edits that keep the shape and change one value or one element.
pub fn changed_values(text: &str) -> Edits {
    let tree = Json::parse(text);
    let mut out = vec![];
    for path in paths(&tree) {
        let mut push = |label, edit: &dyn Fn(&mut Json)| {
            let mut copy = tree.clone();
            edit(find(&mut copy, &path));
            if copy != tree {
                out.push((label, name(&path), copy.write()));
            }
        };
        let key = path.last();
        match find(&mut tree.clone(), &path) {
            Json::Text(s) if s.len() == 64 => {
                let flipped = if s.starts_with('0') { "1" } else { "0" }.to_owned() + &s[1..];
                push("digest", &|x| *x = flipped.as_str().into());
                push("digest", &|x| *x = "0".repeat(64).as_str().into());
            }
            Json::Text(s) => match s.parse::<i128>() {
                Ok(n) => {
                    push("exact number", &|x| {
                        *x = (n + 1).to_string().as_str().into()
                    });
                    if key != Some(&Part::Key("den".into())) {
                        push("exact number", &|x| {
                            *x = (n - 1).to_string().as_str().into()
                        });
                        push("exact number", &|x| *x = (-n).to_string().as_str().into());
                        push("exact number", &|x| {
                            *x = i128::MIN.to_string().as_str().into()
                        });
                    }
                    push("exact number", &|x| {
                        *x = i128::MAX.to_string().as_str().into()
                    });
                }
                Err(_) => {
                    push("text", &|x| {
                        *x = (x.text().to_owned() + "2").as_str().into()
                    });
                    push("text", &|x| *x = "c_other.v1".into());
                    push("text", &|x| *x = "cert_0123456789abcdef".into());
                }
            },
            Json::Raw(s) if s == "true" => push("flag", &|x| *x = Json::Raw("false".into())),
            Json::Raw(s) if s == "false" => push("flag", &|x| *x = Json::Raw("true".into())),
            Json::Raw(s) if s == "null" => push("null", &|x| *x = Json::from(1)),
            Json::Raw(s) => {
                // A share is the only number with a fraction.
                let n: i64 = s.parse().unwrap_or(0);
                push("count", &|x| *x = Json::from(n + 1));
                push("count", &|x| *x = Json::from((n - 1).max(0)));
                push("count", &|x| *x = Json::from(n * 2 + 1));
            }
            Json::List(all) => {
                for at in 0..all.len() {
                    push("element removed", &|x| drop(x.list().remove(at)));
                    push("element repeated", &|x| {
                        let copy = x[at].clone();
                        x.list().push(copy);
                    });
                    push("element moved", &|x| x.list().rotate_left(at));
                }
            }
            Json::Map(fields) => {
                for key in fields.keys() {
                    push("field removed", &|x| drop(x.map().remove(key)));
                }
            }
        }
    }
    out
}
