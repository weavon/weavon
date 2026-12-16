//! Each page that the reader gives also encodes.

use super::{PageSource, document, only_page, run};

/// A finite PDF number that is larger than `f32::MAX`.
const HUGE: &str = "340282366920938463463374607431768211456000";
const TINY: &str = "0.000000000000000001";
const LARGE: &str = "100000000000000000000";

#[test]
fn values_beyond_f32_give_a_page_that_encodes() {
    let content = format!(
        "q {HUGE} w 100 100 m 200 100 l S Q\n\
         q [{HUGE} 2] 0 d 100 120 m 200 120 l S Q\n\
         q [2 2] {HUGE} d 100 140 m 200 140 l S Q\n\
         q {LARGE} 0 0 {LARGE} 0 0 cm {LARGE} w {TINY} {TINY} m 0.000000000000000003 {TINY} l S Q\n\
         q BT /F1 10 Tf {HUGE} Tc 100 600 Td (AB) Tj ET Q\n\
         BT /F1 10 Tf 100 500 Td (Kept) Tj ET\n"
    );
    let page = only_page(&document(
        "/MediaBox [0 0 612 792]",
        &[PageSource {
            entries: "",
            content: &content,
        }],
    ));
    let encoded = page.encode();
    assert!(encoded.is_ok(), "{encoded:?}");
    assert!(!run(&page, "Kept").is_invisible());
}
