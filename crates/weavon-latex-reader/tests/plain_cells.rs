//! Tables with cells of plain text, which one scan reads.

mod support;

#[cfg(test)]
mod tests {
    use weavon_latex_reader_core::parse::PLAIN_SCANS;

    use crate::support::eval;

    #[test]
    fn a_plain_cell_gives_the_result_of_the_full_rules() {
        const PARTS: &[&str] = &[
            " ", "\n", "\n\n", "a", "1.5", "a b", "é", "€", "-", "--", "'", "`", "\"", "~", "[",
            "]", "<", "*", "% c\n", "{b}", "\\par ", "\\t ", "\\t c", "\\u ", "$x$", "\\&",
        ];
        let assert_same = |cells: &str| {
            let input = format!(
                "\\def\\t{{a b}}\\newcommand{{\\u}}{{ }}\\begin{{tabular}}{{ll}}{cells}\\end{{tabular}}"
            );
            let results = [false, true].map(|plain| {
                PLAIN_SCANS.with(|scans| scans.set(plain));
                ["latex", "latex-smart+raw_tex"].map(|from| eval(from, &input, false, true, &[]))
            });
            assert_eq!(results[0], results[1], "{input:?}");
        };
        for first in PARTS {
            for second in PARTS {
                assert_same(&format!("{first}{second}"));
                assert_same(&format!("{first}&{second}\\\\{second}{first}&"));
                for third in PARTS {
                    assert_same(&format!("{first}{second}{third}&"));
                }
            }
        }
    }

    /// `MAX_SCAN` is 1,024 tokens. With two tokens in each part, the counts give
    /// lengths near one scan and near two scans.
    #[test]
    fn a_text_of_many_scans_gives_the_result_of_the_full_rules() {
        for part in ["a.", "a ", "a-", "a'", "a%\n", "a~", "é", "a\n"] {
            for count in (509..515).chain(1021..1027) {
                let text = part.repeat(count);
                let input = format!(
                    "\\begin{{tabular}}{{l}}{text}&-{text}\\end{{tabular}}\n\n\
                     \\emph{{{text}}}\\texttt{{{text}}}\\foo{{{text}}}[\\label{{{text}}}\\url{{{text}}}\n\n\
                     \\foo{comments}[a]{text}-{text}",
                    comments = "%\n".repeat(count),
                );
                let results = [false, true].map(|plain| {
                    PLAIN_SCANS.with(|scans| scans.set(plain));
                    eval("latex", &input, false, true, &[])
                });
                assert_eq!(results[0], results[1], "{count} {part:?}");
            }
        }
    }

    #[test]
    fn the_plain_cells_of_a_nested_table_are_not_copies() {
        let rows = "a & b & c & d & e & f & g & h & i & j \\\\\n".repeat(2_000);
        let table = format!("\\begin{{tabular}}{{llllllllll}}\n{rows}\\end{{tabular}}");
        let input = format!("\\begin{{tabular}}{{l}}{table}\\end{{tabular}}");
        let (code, native, messages) = eval("latex", &input, false, false, &[]);
        assert_eq!((code, messages.as_str()), (0, ""));
        assert_eq!(native.matches("Str \"j\"").count(), 2_000);
    }
}
