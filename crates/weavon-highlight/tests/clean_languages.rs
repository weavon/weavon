//! Regression cases of the clean-room languages and of CSV: inputs written for the
//! black-box runs, with the tokens of the oracle (<!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->).
//!
//! A case of a file in `replay/clean_languages/` starts with the line `@@ case`, the name,
//! the classes and, for inline code, `inline`, with a tab between the parts. The code
//! and the line `@@ tokens` follow. Then each source line has one line of
//! `class:text` tokens with tabs between them (`--` for `Normal`, a tab as `\t`, a
//! backslash as `\\`). `tools/oracle-tokens.py` compares each case with the oracle.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a failed step stops the test with a panic"
)]

use std::collections::HashSet;

use weavon_highlight::{Registry, SourceLine, TokenType};

/// The token dump of highlighted lines. The writers merge neighbouring
/// `Normal` text, so the dump does too.
fn dump(lines: Option<Vec<SourceLine>>, inline: bool) -> String {
    let Some(lines) = lines else {
        return "NOT-HIGHLIGHTED\n".to_string();
    };
    let lines: Vec<SourceLine> = if inline {
        let mut one = Vec::new();
        for (i, line) in lines.into_iter().enumerate() {
            if i > 0 {
                one.push((TokenType::Normal, "\n".to_string()));
            }
            one.extend(line);
        }
        vec![one]
    } else {
        lines
    };
    let mut out = String::new();
    for line in lines {
        let mut tokens: Vec<(&str, String)> = Vec::new();
        for (t, text) in line {
            let class = match t.html_class() {
                "" => "--",
                class => class,
            };
            match tokens.last_mut() {
                _ if class == "--" && text.is_empty() => {}
                Some(last) if class == "--" && last.0 == "--" => last.1.push_str(&text),
                _ => tokens.push((class, text)),
            }
        }
        let tokens: Vec<String> = tokens
            .iter()
            .map(|(class, text)| {
                format!(
                    "{class}:{}",
                    text.replace('\\', "\\\\").replace('\t', "\\t")
                )
            })
            .collect();
        out.push_str(&tokens.join("\t"));
        out.push('\n');
    }
    out
}

struct Case<'a> {
    name: &'a str,
    classes: &'a str,
    inline: bool,
    code: &'a str,
    expected: &'a str,
}

fn parse_cases(file: &str) -> Result<Vec<Case<'_>>, String> {
    let Some(body) = file.strip_prefix("@@ case\t") else {
        return Err("replay file must start with `@@ case\\t`".into());
    };
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for case in body.split("@@ case\t") {
        let Some((input, expected)) = case.split_once("\n@@ tokens\n") else {
            return Err("missing `\\n@@ tokens\\n` separator".into());
        };
        if !expected.ends_with('\n') {
            return Err("token dump must end with a newline".into());
        }
        let Some((header, code)) = input.split_once('\n') else {
            return Err("missing newline after case header".into());
        };
        let fields: Vec<&str> = header.split('\t').collect();
        let (name, classes, inline) = match fields[..] {
            [name, classes] if !name.is_empty() && !classes.is_empty() => (name, classes, false),
            [name, classes, "inline"] if !name.is_empty() && !classes.is_empty() => {
                (name, classes, true)
            }
            _ => return Err(format!("bad case header: {header}")),
        };
        if !seen.insert((name, classes, inline, code)) {
            return Err(format!("duplicate case identity: {name}"));
        }
        out.push(Case {
            name,
            classes,
            inline,
            code,
            expected,
        });
    }
    Ok(out)
}

fn check_cases(file: &str, count: usize) -> Result<(), String> {
    let registry = Registry::embedded();
    let cases = parse_cases(file)?;
    if cases.len() != count {
        return Err(format!("expected {count} cases, got {}", cases.len()));
    }
    let mut failed = Vec::new();
    for case in cases {
        let classes: Vec<String> = case.classes.split(',').map(str::to_string).collect();
        let lines = registry
            .highlight_classes(&classes, case.code, 128)
            .and_then(Result::ok)
            .map(|c| c.lines);
        let got = dump(lines, case.inline);
        if got != case.expected {
            failed.push(format!("{}:\n{got}", case.name));
        }
    }
    if failed.is_empty() {
        Ok(())
    } else {
        Err(failed.join("\n"))
    }
}

/// Checks each case of `file`, which must hold `count` cases.
fn assert_cases(file: &str, count: usize) {
    if let Err(message) = check_cases(file, count) {
        panic!("{message}");
    }
}

#[test]
fn clean_languages_give_the_tokens_of_the_oracle() {
    assert_cases(include_str!("replay/clean_languages/unit_a.txt"), 80);
}

#[test]
fn unit_c_gives_the_tokens_of_the_oracle() {
    assert_cases(include_str!("replay/clean_languages/unit_c.txt"), 14);
}

#[test]
fn csv_gives_the_exact_tokens_of_the_oracle() {
    assert_cases(include_str!("replay/clean_languages/unit_csv.txt"), 14);
}

#[test]
fn unit_d_gives_the_tokens_of_the_oracle() {
    assert_cases(include_str!("replay/clean_languages/unit_d.txt"), 13);
}

#[test]
fn unit_e_gives_the_exact_tokens_of_the_oracle() {
    assert_cases(include_str!("replay/clean_languages/unit_e.txt"), 10);
}

#[test]
fn unit_fg_gives_the_tokens_of_the_oracle() {
    assert_cases(include_str!("replay/clean_languages/unit_fg.txt"), 25);
}

#[test]
fn bash_gives_the_exact_tokens_of_the_oracle() {
    assert_cases(include_str!("replay/clean_languages/unit_bash.txt"), 191);
}

#[test]
fn the_corpus_languages_give_the_exact_tokens_of_the_oracle() {
    assert_cases(include_str!("replay/clean_languages/unit_lua.txt"), 3);
    assert_cases(include_str!("replay/clean_languages/unit_yaml.txt"), 127);
    assert_cases(include_str!("replay/clean_languages/unit_c_family.txt"), 6);
    assert_cases(include_str!("replay/clean_languages/unit_css.txt"), 1);
    assert_cases(include_str!("replay/clean_languages/unit_latex.txt"), 5);
    assert_cases(
        include_str!("replay/clean_languages/unit_web_and_shell.txt"),
        10,
    );
    assert_cases(include_str!("replay/clean_languages/unit_html.txt"), 3);
    assert_cases(include_str!("replay/clean_languages/unit_markdown.txt"), 6);
    assert_cases(include_str!("replay/clean_languages/unit_python.txt"), 5);
}

#[test]
fn replay_validation_rejects_tampered_inputs() {
    let valid = "@@ case\tbash/demo\tbash\nx --f\n@@ tokens\nex:x\t--: \tat:--f\n";
    assert!(check_cases(valid, 1).is_ok());

    let prefixed = format!("garbage\n{valid}");
    assert!(parse_cases(&prefixed).is_err());

    let bad_flag = "@@ case\tbash/demo\tbash\tINVALID\nx --f\n@@ tokens\nex:x\t--: \tat:--f\n";
    assert!(parse_cases(bad_flag).is_err());

    let duplicated = format!("{valid}{valid}");
    assert!(parse_cases(&duplicated).is_err());

    let distinct_same_name =
        format!("{valid}@@ case\tbash/demo\tbash\tx --g\n@@ tokens\nex:x\t--: \tat:--g\n");
    assert!(parse_cases(&distinct_same_name).is_err());
    let distinct_same_name_valid =
        format!("{valid}@@ case\tbash/demo\tbash\nx --g\n@@ tokens\nex:x\t--: \tat:--g\n");
    assert!(check_cases(&distinct_same_name_valid, 2).is_ok());

    let trailing_space = "@@ case\tbash/demo\tbash\nx --f\n@@ tokens\nex:x\t--: \tat:--f \n";
    assert!(check_cases(trailing_space, 1).is_err());
}

#[test]
fn oversized_dynamic_delimiters_return_a_highlight_error() {
    let registry = Registry::embedded();
    let tag = "x".repeat(128 * 1024);
    let equals = "=".repeat(128 * 1024);
    for (language, code) in [
        ("lua", format!("local s = [{equals}[\nbody\n]{equals}]")),
        ("sqlpostgresql", format!("SELECT ${tag}$\nbody\n${tag}$;")),
        ("php", format!("<?php $x = <<<{tag}\nbody\n{tag};")),
        ("perl", format!("my $x = <<{tag};\nbody\n{tag}")),
    ] {
        let start = std::time::Instant::now();
        let result = registry.highlight_classes(&[language.to_string()], &code, 128);
        assert!(
            matches!(result, Some(Err(ref err)) if err.starts_with("Dynamic regular expression exceeds its budget")),
            "{language} did not reject its oversized delimiter"
        );
        eprintln!(
            "{language} rejected its 128 KiB delimiter in {:?}",
            start.elapsed()
        );
    }
}

#[test]
fn perl_transliteration_skips_escapes_and_reaches_later_tokens() -> Result<(), String> {
    let registry = Registry::embedded();
    let classes = ["perl".to_string()];
    for (search, replacement) in [(r"a\/b", r"c\/d"), (r"a\\", "b"), ("a", "b")] {
        let spans = format!("tr/{search}/{replacement}/");
        let code = format!("{spans}; print 1;");
        let output = registry
            .highlight_classes(&classes, &code, 128)
            .ok_or("Perl syntax is missing")??;
        assert_eq!(output.lines[0][0], (TokenType::Other, spans));
        assert!(output.lines[0].contains(&(TokenType::Function, "print".to_string())));
    }
    let search = r"a\/".repeat(16 * 1024);
    let code = format!("tr/{search}/b/; print 1;");
    let output = registry
        .highlight_classes(&classes, &code, 128)
        .ok_or("Perl syntax is missing")??;
    assert!(output.lines[0].contains(&(TokenType::Function, "print".to_string())));
    Ok(())
}

/// A developer aid for new cases: prints the token dump of each input of
/// the JSON file in `WEAVON_PROBE_INPUT` (a list of `[classes, code]`).
/// Run it with `cargo test -p weavon-highlight --test clean_languages --
/// --ignored --nocapture probe_inputs`.
#[test]
#[ignore = "a developer aid that needs WEAVON_PROBE_INPUT"]
fn probe_inputs() {
    let Ok(path) = std::env::var("WEAVON_PROBE_INPUT") else {
        return;
    };
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let inputs: Vec<(String, String)> = serde_json::from_str(&text).unwrap_or_default();
    let registry = Registry::embedded();
    let dumps: Vec<String> = inputs
        .iter()
        .map(|(classes, code)| {
            let classes: Vec<String> = classes.split(',').map(str::to_string).collect();
            let lines = registry
                .highlight_classes(&classes, code, 128)
                .and_then(Result::ok)
                .map(|c| c.lines);
            dump(lines, false)
        })
        .collect();
    println!(
        "PROBE-OUTPUT {}",
        serde_json::to_string(&dumps).unwrap_or_default()
    );
}
