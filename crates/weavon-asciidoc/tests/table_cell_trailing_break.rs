//! A table cell that ends in a hard break stays on its row, as in Pandoc
//! 3.14. A blank line after the first row would make Asciidoctor treat
//! that row as a header.

mod support;

use support::{check, from_html};
use weavon_core::WrapOption;

#[test]
fn simple_cells_stay_on_their_row() {
    let html = "<table>\n<tr><td><b>Head1</b><br></td><td><b>Head2</b><br></td></tr>\n\
                <tr><td>a<br></td><td>b</td></tr>\n</table>";
    check(
        &from_html(html),
        WrapOption::WrapNone,
        "[width=\"100%\",cols=\"50%,50%\",]\n|===\n|*Head1* + |*Head2* +\n|a + |b\n|===\n",
    );
}

#[test]
fn a_cell_of_only_breaks_keeps_one_line_per_break() {
    let html = "<table><tr><td>a<br><br></td><td>c<br></td></tr></table>";
    check(
        &from_html(html),
        WrapOption::WrapNone,
        "[width=\"100%\",cols=\"50%,50%\",]\n|===\n|a +\n + |c +\n|===\n",
    );
}

#[test]
fn block_cells_get_one_blank_line_after_them() {
    let html = "<table><tr><td><p>a</p><p>b<br></p></td><td>c<br></td></tr></table>";
    check(
        &from_html(html),
        WrapOption::WrapNone,
        "[width=\"100%\",cols=\"50%,50%\",]\n|===\na|\na\n\nb +\n\n|c +\n|===\n",
    );
}
