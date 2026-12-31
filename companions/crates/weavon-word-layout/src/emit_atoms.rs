use super::*;
use weavon_flow::BboxSp;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum AtomKind {
    Text,
    Math,
    Drawing,
    Table,
    Cell,
    Header,
    Footer,
    Footnote,
    Endnote,
    Field,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageAtom {
    pub page: u64,
    pub paint_order: u64,
    pub block: usize,
    pub kind: AtomKind,
    pub bbox: BboxSp,
    pub text: String,
    pub logical_byte: usize,
    pub paint_digest: Digest32,
}
impl PageAtom {
    pub fn bbox_pt(&self) -> [f64; 4] {
        let b = self.bbox;
        let x = pts(b.x.0);
        let y = pts(b.y.0);
        [x, y, x + pts(b.width.0), y + pts(b.height.0)]
    }
}
pub(crate) fn digest(
    replay: &WordReplayOutput,
    atoms: &[PageAtom],
    fonts: Digest32,
    f: &mut Fuel,
) -> Result<Digest32> {
    let mut hash = Sha256::new();
    hash.update(b"weavon.word.atoms.v1/top-left");
    hash.update(fonts.as_bytes());
    hash.update(&(replay.pages.len() as u64).to_be_bytes());
    let mut pending = atoms.iter().peekable();
    for page in &replay.pages {
        f.step(32)?;
        hash.update(&page.page.to_be_bytes());
        hash.update(&page.width_sp.0.to_be_bytes());
        hash.update(&page.height_sp.0.to_be_bytes());
        let mut order = 0u64;
        while let Some(atom) = pending.next_if(|a| a.page == page.page) {
            f.step(
                atom.text
                    .len()
                    .checked_add(104)
                    .ok_or(BudgetError::Overflow)?,
            )?;
            if atom.paint_order != order {
                return Err(WordLayoutError::Invalid("paint order"));
            }
            hash.update(&[atom.kind as u8]);
            for value in [
                order,
                atom.block as u64,
                atom.logical_byte as u64,
                atom.text.len() as u64,
            ] {
                hash.update(&value.to_be_bytes());
            }
            let b = atom.bbox;
            for v in [
                b.x,
                b.y,
                b.right().ok_or(BudgetError::Overflow)?,
                b.bottom().ok_or(BudgetError::Overflow)?,
            ] {
                hash.update(&v.0.to_be_bytes());
            }
            hash.update(atom.text.as_bytes());
            hash.update(atom.paint_digest.as_bytes());
            order += 1;
        }
        hash.update(&[255]);
        hash.update(&order.to_be_bytes());
    }
    if pending.next().is_some() {
        return Err(WordLayoutError::Invalid("atom page"));
    }
    Ok(hash.finalize())
}
