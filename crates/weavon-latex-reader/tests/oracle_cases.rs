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

    /// Pandoc shows the rest of the row in each cell with such a URL. The
    /// reader does so only for a row that is not wide.
    #[test]
    fn a_wide_row_with_urls_repeats_no_cell() {
        let cells = 1_000;
        let row = vec![r"\url{a%b}"; cells].join("&");
        let input =
            format!("\\begin{{tabular}}{{*{{{cells}}}{{l}}}}\n{row}\\\\\n\\end{{tabular}}\n");
        let (exit, native, _) = eval("latex", &input, false, false, &[]);
        assert_eq!(exit, 0);
        // The text and the target of the link of each cell.
        assert_eq!(native.matches("a%b").count(), 2 * cells);
    }
}
