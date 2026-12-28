//! A cell's own alignment is written even when its column has the same
//! alignment, as in <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.

mod support;

use support::{check, from_html};
use weavon_core::WrapOption;

#[test]
fn cell_alignment_matching_the_column_is_kept() {
    let html = "<table>\n<tr><td align=\"center\"><b>maskulin</b></td>\
                <td align=\"center\"><b>feminin</b></td></tr>\n\
                <tr><td>a</td><td>b</td></tr>\n</table>";
    check(
        &from_html(html),
        WrapOption::WrapNone,
        "[cols=\"^,^\",]\n|===\n^|*maskulin* ^|*feminin*\n|a |b\n|===\n",
    );
}

#[test]
fn cell_alignment_from_col_elements_and_headers() {
    let html = "<table><col align=\"right\"><col><tr><td align=\"right\">a</td>\
                <td align=\"left\">b</td></tr><tr><td>c</td><td align=\"center\">d</td></tr></table>";
    check(
        &from_html(html),
        WrapOption::WrapNone,
        "[cols=\">,<\",]\n|===\n>|a <|b\n|c ^|d\n|===\n",
    );
    let header = "<table><tr><th align=\"center\">a</th></tr><tr><td align=\"center\">c</td></tr>\
                  <tr><td>c</td></tr></table>";
    check(
        &from_html(header),
        WrapOption::WrapNone,
        "[cols=\"^\",options=\"header\",]\n|===\n^|a\n^|c\n|c\n|===\n",
    );
}

#[test]
fn spanning_cell_keeps_its_alignment() {
    let html = "<table><tr><td align=\"center\" colspan=\"2\">a</td></tr>\
                <tr><td>c</td><td>d</td></tr></table>";
    check(
        &from_html(html),
        WrapOption::WrapNone,
        "[cols=\"^,^\",]\n|===\n2+^|a\n|c |d\n|===\n",
    );
}
