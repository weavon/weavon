use super::*;
use unicode::{Joining, joining};

/// Choose the contextual form of each letter from its neighbors. Syriac Alaph
/// has two more forms at the end of a word and one inside it.
pub(super) fn forms(v: &mut [Glyph]) {
    let mut last: Option<usize> = None;
    for i in 0..v.len() {
        let kind = joining(v[i].source);
        if kind == Joining::T {
            continue;
        }
        if kind == Joining::U {
            last = None;
            continue;
        }
        v[i].form = *b"isol";
        if let Some(j) = last {
            let left = joining(v[j].source);
            let alaph = v[i].source == 'ܐ';
            if matches!(left, Joining::L | Joining::D | Joining::C)
                && matches!(kind, Joining::R | Joining::D | Joining::C)
            {
                v[j].form = if v[j].form == *b"fina" {
                    *b"medi"
                } else {
                    *b"init"
                };
                v[i].form = *b"fina"
            } else if v[j].source == 'ܐ' {
                v[j].form = match &v[j].form {
                    b"fina" => *b"med2",
                    b"fin2" | b"fin3" => *b"isol",
                    form => *form,
                }
            }
            if alaph && matches!(left, Joining::R | Joining::D) && v[i].form == *b"isol" {
                v[i].form = if matches!(v[j].source, 'ܕ' | 'ܖ' | 'ܪ' | 'ܯ') {
                    *b"fin3"
                } else {
                    *b"fin2"
                }
            }
        }
        last = Some(i);
    }
    for g in v {
        g.state.mask |= match &g.form {
            b"isol" => mask::ISOL,
            b"fina" => mask::FINA,
            b"fin2" => mask::FIN2,
            b"fin3" => mask::FIN3,
            b"medi" => mask::MEDI,
            b"med2" => mask::MED2,
            b"init" => mask::INIT,
            _ => 0,
        }
    }
}
