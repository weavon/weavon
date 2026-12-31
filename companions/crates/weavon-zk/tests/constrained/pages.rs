use super::*;
use crate::Error;
use crate::origin::{
    HEIGHT,
    support::{TestCoins, fuel, multi::DOCS},
};

#[test]
fn locked_inventory() -> Result<()> {
    for case in [DOCS[1], DOCS[3], DOCS[5], DOCS[10]] {
        let path = case.path();
        let projection = path.statement();
        let s = case.statement(&path, &projection);
        let mut g = compile(&s, Some(&case.tape().0), &mut fuel())?;
        std::eprintln!(
            "links={} xors={} rows={} gates={} residuals={}",
            g.links.len(),
            g.xors.len(),
            g.groups.iter().map(|b| b.height()).sum::<usize>(),
            g.groups.iter().map(|b| b.net.gates()).sum::<usize>(),
            g.direct()
        );
        assert_eq!(g.direct(), 0);
        g.finish(HEIGHT)?;
    }
    Ok(())
}

#[test]
fn inconsistent_multipage_proofs() -> Result<()> {
    let case = DOCS[1];
    let path = case.path();
    let projection = path.statement();
    let s = case.statement(&path, &projection);
    for (i, edit) in [
        "page count",
        "page five",
        "signature",
        "reading order",
        "hidden text",
    ]
    .into_iter()
    .enumerate()
    {
        let mut f = fuel();
        let ctx = PROFILE.prepare(&s, true, &mut f)?;
        let mut tape = if i == 4 { DOCS[9].tape() } else { case.tape() };
        let src = core::str::from_utf8(case.pdf).map_err(|_| Error::Source)?;
        let pos = match i {
            0 => Some(src.find("/Count 8").ok_or(Error::Source)? + 7),
            1 => Some(src.find("(Contact)").ok_or(Error::Source)? + 1),
            2 => {
                let start = src.find("/Contents <").ok_or(Error::Source)? + 11;
                let len = usize::from_str_radix(&src[start + 4..start + 8], 16)
                    .map_err(|_| Error::Cms)?;
                Some(start + 2 * (len + 4) - 1)
            }
            _ => None,
        };
        if let Some(pos) = pos {
            tape.0[pos + 4] ^= 1;
        }
        let mut grid = Grid::new(true, Wiring::of(&s)?);
        let mut form = grid.pages(&s, &tape.0)?;
        if i >= 3 {
            assert_eq!(grid.direct(), 0);
        }
        if i == 3 {
            form.digests.swap(7, 8);
        }
        grid.page_inventory(&s, form, &mut f)?;
        assert_ne!(grid.direct(), 0);
        let proof = PROFILE.generate(grid, ctx, &mut TestCoins(164 + i as u64), &mut f)?;
        assert_eq!(
            verify_constrained(&s, &proof, &mut f),
            Err(Error::Reduction("sumcheck")),
            "{edit}"
        );
        std::eprintln!("{edit} rejected after full proof generation");
    }
    Ok(())
}
