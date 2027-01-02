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

/// Checks each case of `file`, which must hold `count` cases.
fn assert_cases(file: &str, count: usize) {
    let registry = Registry::embedded();
    let mut failed = Vec::new();
    let cases: Vec<&str> = file.split("@@ case\t").skip(1).collect();
    assert_eq!(cases.len(), count);
    for case in cases {
        let (input, expected) = case.split_once("\n@@ tokens\n").unwrap();
        let (header, code) = input.split_once('\n').unwrap();
        let fields: Vec<&str> = header.split('\t').collect();
        let (name, classes, inline) = match fields[..] {
            [name, classes] => (name, classes, false),
            [name, classes, "inline"] => (name, classes, true),
            _ => panic!("bad case header: {header}"),
        };
        let classes: Vec<String> = classes.split(',').map(str::to_string).collect();
        let lines = registry
            .highlight_classes(&classes, code, 128)
            .and_then(Result::ok)
            .map(|c| c.lines);
        let got = dump(lines, inline);
        if got != expected {
            failed.push(format!("{name}:\n{got}"));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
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
