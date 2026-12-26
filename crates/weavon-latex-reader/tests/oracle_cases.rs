//! Replays `oracle_cases.jsonl`: LaTeX inputs with the exit code, the native
//! output and the error text that `tools/oracle_cases.py` records from Pandoc.

mod support;

#[cfg(test)]
mod tests {
    use weavon_ast::json::{self, JsonKind, JsonValue};
    use weavon_core::CompatMode;

    use crate::support::{eval, eval_in};

    fn text<'a>(case: JsonValue<'a>, key: &str) -> &'a str {
        case.lookup(key).and_then(|value| value.as_str()).unwrap()
    }

    #[test]
    fn the_cases_give_the_result_of_pandoc() {
        let mut failures = Vec::new();
        for line in include_str!("oracle_cases.jsonl").lines() {
            let tape = json::parse_value(line, json::DEFAULT_MAX_DEPTH).unwrap();
            let case = tape.root();
            let (from, input) = (text(case, "from"), text(case, "input"));
            let Some(JsonKind::Number(exit)) = case.lookup("exit").map(|value| value.kind()) else {
                panic!("a case without an exit code: {line}");
            };
            let want = (
                exit.parse().unwrap(),
                text(case, "stdout").to_owned(),
                text(case, "stderr").to_owned(),
            );
            let mut check = |mode: &str, got: (i32, String, String)| {
                if got != want {
                    failures.push(format!(
                        "{} {from} {mode} {input:?}\n  want {want:?}\n  got  {got:?}",
                        text(case, "area")
                    ));
                }
            };
            check("compat", eval(from, input, false, false, &[]));
            if case.lookup("native_mode").is_some() {
                check(
                    "native",
                    eval_in(CompatMode::Native, from, input, false, false, &[]),
                );
            }
        }
        assert!(
            failures.is_empty(),
            "{} failures\n{}",
            failures.len(),
            failures.join("\n")
        );
    }

    /// A table with one row of `cells` cells that each hold a URL.
    fn url_row(cells: usize) -> String {
        let row = vec![r"\url{a%b}"; cells].join("&");
        format!("\\begin{{tabular}}{{*{{{cells}}}{{l}}}}\n{row}\\\\\n\\end{{tabular}}\n")
    }

    /// Pandoc shows the rest of the row in each cell with such a URL, so each
    /// cell holds its own link and the links of the cells after it.
    #[test]
    fn a_row_with_urls_repeats_its_cells_whatever_text_follows_the_table() {
        for cells in [203, 500] {
            let table = url_row(cells);
            let padded = format!("{table}%{}\n", "x".repeat(4096));
            for input in [table, padded] {
                let (exit, native, _) = eval("latex", &input, false, false, &[]);
                assert_eq!(exit, 0);
                assert_eq!(native.matches("Link").count(), cells * (cells + 1) / 2);
            }
        }
    }

    /// The short cells after the URLs repeat too, and the document converts.
    #[test]
    fn a_row_of_urls_and_short_cells_repeats_its_cells() {
        let (urls, short) = (300, 1_000);
        let row = [vec![r"\url{%}"; urls], vec!["a"; short]]
            .concat()
            .join("&");
        let cells = urls + short;
        let input =
            format!("\\begin{{tabular}}{{*{{{cells}}}{{l}}}}\n{row}\\\\\n\\end{{tabular}}\n");
        let (exit, native, stderr) = eval("latex", &input, false, false, &[]);
        assert_eq!((exit, stderr.as_str()), (0, ""));
        assert_eq!(native.matches("Link").count(), urls * (urls + 1) / 2);
    }

    /// The reader repeats the cells only of a row that is not too wide.
    #[test]
    fn a_wide_row_with_urls_repeats_no_cell() {
        for cells in [1_000, 24_000] {
            let (exit, native, _) = eval("latex", &url_row(cells), false, false, &[]);
            assert_eq!(exit, 0);
            assert_eq!(native.matches("Link").count(), cells);
        }
    }
}
