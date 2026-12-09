//! Probe: `weavon::convert` with the default limits on the main thread.

use std::io::Write;

const CASES: &[(&str, &str, &str, &str)] = &[
    ("latex", "brace", "{", "}"),
    ("latex", "emph", "\\emph{", "}"),
    ("latex", "begingroup", "\\begingroup ", "\\endgroup "),
    ("latex", "scshape", "\\scshape ", ""),
    ("latex", "MakeUppercase", "\\MakeUppercase{", "}"),
    ("latex", "proof", "\\begin{proof}", "\\end{proof}"),
    ("latex", "alltt", "\\begin{alltt}", "\\end{alltt}"),
    ("markdown", "blockquote", "> ", ""),
    ("markdown", "link", "[", "](u)"),
    ("html", "div", "<div>", "</div>"),
    ("html", "em", "<em>", "</em>"),
];

fn main() {
    for &(from, name, open, close) in CASES {
        for levels in [128usize, 129] {
            let input = if from == "markdown" && name == "blockquote" {
                format!("{}x\n", open.repeat(levels))
            } else {
                format!("{}x{}", open.repeat(levels), close.repeat(levels))
            };
            print!("{from} {name} {levels}: ");
            let _ = std::io::stdout().flush();
            let outcome = match weavon::convert(&input, from, "html") {
                Ok(_) => "ok".to_owned(),
                Err(e) => format!("error: {e}"),
            };
            println!("{outcome}");
        }
    }
    println!("END");
}
