// These Org entity mappings have no identical HTML entity, packed as `key\0val\0`.

fn lookup_pair(table: &'static str, name: &str) -> Option<&'static str> {
    let mut it = table.split('\0');
    while let (Some(k), Some(v)) = (it.next(), it.next()) {
        if k == name {
            return Some(v);
        }
    }
    None
}

pub(super) fn get(name: &str) -> Option<&'static str> {
    if let Some(val) = lookup_pair(
        weavon_data::cold::get(weavon_data::cold::ORG_ENTITIES),
        name,
    ) {
        Some(val)
    } else if name.len() <= 32 {
        weavon_core::shared::named_entity(&weavon_data::concat2(name, ";"))
    } else {
        None
    }
}

pub(super) fn latex_function(name: &str) -> bool {
    const FUNCS: &str = "arccos arcsin arctan arg cos cosh cot coth csc deg det dim exp gcd hom inf ker lg lim liminf limsup ln log max min Pr sec sin sinh sup tan tanh";
    !name.is_empty() && FUNCS.split(' ').any(|f| f == name)
}

pub(super) fn latex_relation(name: &str) -> Option<&'static str> {
    const RELS: &str = "iff\0⇔\0implies\0⟹\0impliedby\0⟸\0in\0∈\0le\0≤\0leq\0≤\0ge\0≥\0geq\0≥\0neq\0≠\0ne\0≠\0to\0→\0rightarrow\0→\0leftarrow\0←\0longrightarrow\0⟶\0longleftarrow\0⟵";
    lookup_pair(RELS, name)
}

#[inline(never)]
pub(super) fn latex_digit_entity(name: &str) -> Option<(&'static str, bool)> {
    let value = get(name)?;
    match name {
        "aleph" | "ell" => Some((value, true)),
        "times" | "pm" | "mp" | "infty" | "nabla" | "Re" | "Im" | "partial" | "exists"
        | "forall" | "neg" | "cdot" | "div" | "cup" | "cap" => Some((value, false)),
        "ldots" | "dots" | "cdots" => None,
        _ if value.chars().next().is_some_and(|c| matches!(c, 'Α'..='Ͽ')) => Some((value, true)),
        _ => None,
    }
}
