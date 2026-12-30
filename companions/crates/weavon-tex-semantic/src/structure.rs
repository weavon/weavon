use crate::{
    Error, Fuel, Result, charge,
    origins::{Origin, Origins},
    outline::Outline,
    tap::{Converged, Image, MathNode, Occurrence, PlacementKind, Record, Role},
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, PartialEq, Eq, Clone)]
pub struct NodeLink {
    pub node: String,
    pub origins: Vec<Origin>,
    pub raw_math: Option<String>,
    pub sequences: Vec<u64>,
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub struct OriginPlacementMap {
    pub sources: Origins,
    pub tokens: BTreeMap<u64, NodeLink>,
    pub by_node: BTreeMap<String, u64>,
    pub by_origin: BTreeMap<Origin, Vec<u64>>,
    pub placements: Vec<Occurrence>,
    /// The logical owner of each mark. A header, a footer or an artifact has none.
    pub by_atom: BTreeMap<(u32, String), Option<u64>>,
}

impl OriginPlacementMap {
    fn new(run: &Converged, f: &mut Fuel) -> Result<Self> {
        charge(f, run.origins.files.len(), 1536)?;
        charge(f, run.origins.frames.len(), 512)?;
        for frame in &run.origins.frames {
            charge(f, frame.args.len(), size_of::<Origin>())?;
        }
        charge(f, run.placements.len(), 2048)?;
        for p in &run.placements {
            charge(f, p.atom_id.len(), 4)?;
            charge(f, p.text.len(), 3)?;
        }
        Ok(Self {
            sources: run.origins.clone(),
            tokens: BTreeMap::new(),
            by_node: BTreeMap::new(),
            by_origin: BTreeMap::new(),
            placements: run.placements.clone(),
            by_atom: BTreeMap::new(),
        })
    }

    fn add(&mut self, id: u64, o: Origin, raw: Option<&str>, f: &mut Fuel) -> Result<()> {
        charge(f, 1, 3072)?;
        charge(f, raw.map_or(0, str::len), 1)?;
        let node = format!("t{id}");
        self.by_node.insert(node.clone(), id);
        self.tokens.insert(
            id,
            NodeLink {
                node,
                origins: vec![o],
                raw_math: raw.map(str::to_owned),
                sequences: Vec::new(),
            },
        );
        self.by_origin.entry(o).or_default().push(id);
        Ok(())
    }

    fn bind(&mut self, id: u64, o: Origin, f: &mut Fuel) -> Result<()> {
        charge(f, 1, 512)?;
        let token = self.tokens.get_mut(&id).ok_or(Error::Origin)?;
        token.origins.push(o);
        self.by_origin.entry(o).or_default().push(id);
        Ok(())
    }

    fn connect(&mut self, run: &Converged, blank: &BTreeSet<u64>, f: &mut Fuel) -> Result<()> {
        let mut primary = blank.clone();
        let mut last = 0;
        for p in &run.placements {
            f.step(128)?;
            let atom = (p.page, p.atom_id.clone());
            if p.page < last || self.by_atom.insert(atom, p.logical).is_some() {
                return Err(Error::Placement);
            }
            last = p.page;
            let Some(id) = p.logical else {
                continue;
            };
            if p.copy.is_none() && p.kind == PlacementKind::Content {
                primary.insert(id);
            }
            let token = self.tokens.get_mut(&id).ok_or(Error::Placement)?;
            token.sequences.push(p.sequence);
        }
        if primary.len() != self.tokens.len() {
            return Err(Error::Placement);
        }
        Ok(())
    }
}

/// The formula has only white space, so it has no paint and no speech.
pub(crate) fn is_blank(node: &MathNode) -> bool {
    use MathNode::*;
    match node {
        Mspace { .. } => true,
        Mtext(s) => s.trim().is_empty(),
        Math { body, .. } | Mrow(body) => body.iter().all(is_blank),
        Intent { node, .. } => is_blank(node),
        _ => false,
    }
}

pub(crate) struct Structure<'a> {
    pub outline: Outline<'a>,
    /// The targets of each word that has a reference or a citation.
    pub links: BTreeMap<u64, Vec<u64>>,
    pub backs: BTreeMap<u64, Vec<u64>>,
    pub figures: BTreeMap<u64, (&'a str, &'a Image)>,
    pub joined: BTreeSet<u64>,
    pub map: OriginPlacementMap,
}

pub(crate) fn structure<'a>(run: &'a Converged, f: &mut Fuel) -> Result<Structure<'a>> {
    charge(f, run.records.len(), 1024)?;
    let outline = Outline::new(run, f)?;
    let mut map = OriginPlacementMap::new(run, f)?;
    let mut words = BTreeSet::new();
    let mut blank = BTreeSet::new();
    let live = |id: &u64| !outline.discarded.contains(id);
    for r in &run.records {
        f.step(64)?;
        match r {
            Record::Open(id, Role::Figure, o) if live(id) => map.add(*id, *o, None, f)?,
            Record::Word(id, _, o) if live(id) => {
                map.add(*id, *o, None, f)?;
                words.insert(*id);
            }
            Record::Formula(id, tree, source, o) if live(id) => {
                map.add(*id, *o, source.as_deref(), f)?;
                if is_blank(tree) {
                    blank.insert(*id);
                }
            }
            _ => {}
        }
    }
    let mut labels = BTreeMap::new();
    let mut refs = Vec::new();
    let mut alts = BTreeMap::new();
    let mut images = BTreeMap::new();
    let mut joined = BTreeSet::new();
    let is_figure = |id: &u64| outline.roles.get(id) == Some(&Role::Figure);
    for r in &run.records {
        f.step(64)?;
        match r {
            Record::Extra(id, o) if live(id) => map.bind(*id, *o, f)?,
            Record::Label(id, key) if live(id) => {
                f.step(key.len().saturating_mul(64))?;
                if !outline.roles.contains_key(id) {
                    return Err(Error::InvalidStructure);
                }
                if labels.insert(key.as_str(), *id).is_some() {
                    return Err(Error::Duplicate);
                }
            }
            Record::Reference(id, key, cite) if live(id) => refs.push((*id, key.as_str(), *cite)),
            Record::Alt(id, s, o) if live(id) => {
                if !is_figure(id) || alts.insert(*id, s.as_str()).is_some() {
                    return Err(Error::InvalidStructure);
                }
                map.bind(*id, *o, f)?;
            }
            Record::Image(id, image) if live(id) => {
                if !is_figure(id) || images.insert(*id, image).is_some() {
                    return Err(Error::InvalidStructure);
                }
            }
            Record::Join(id) if live(id) => {
                if !map.tokens.contains_key(id) {
                    return Err(Error::InvalidStructure);
                }
                joined.insert(*id);
            }
            _ => {}
        }
    }
    let mut figures = BTreeMap::new();
    let mut paths = BTreeMap::new();
    for (id, role) in &outline.roles {
        if *role != Role::Figure {
            continue;
        }
        let alt = *alts.get(id).ok_or(Error::MissingAlt(*id))?;
        let image = *images.get(id).ok_or(Error::MissingImage(*id))?;
        f.step(image.path.len().saturating_mul(64))?;
        if paths
            .insert(&image.path, image.digest)
            .is_some_and(|d| d != image.digest)
        {
            return Err(Error::Duplicate);
        }
        figures.insert(*id, (alt, image));
    }
    let mut links: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    let mut backs: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    let mut known = BTreeSet::new();
    for (id, key, cite) in refs {
        f.step(key.len().saturating_mul(64))?;
        charge(f, 1, 256)?;
        let target = *labels.get(key).ok_or(Error::InvalidStructure)?;
        if !words.contains(&id) || cite && outline.roles[&target] != Role::BibItem {
            return Err(Error::InvalidStructure);
        }
        if known.insert((id, target)) {
            links.entry(id).or_default().push(target);
            backs.entry(target).or_default().push(id);
        }
    }
    map.connect(run, &blank, f)?;
    Ok(Structure {
        outline,
        links,
        backs,
        figures,
        joined,
        map,
    })
}

use weavon_base::BoundedBuf;

fn number(out: &mut BoundedBuf, n: u64, f: &mut Fuel) -> Result<()> {
    f.step(8)?;
    out.extend_from_slice(&n.to_be_bytes(), f)?;
    Ok(())
}
pub(crate) fn blob(out: &mut BoundedBuf, s: &[u8], f: &mut Fuel) -> Result<()> {
    number(out, s.len() as u64, f)?;
    f.step(s.len())?;
    out.extend_from_slice(s, f)?;
    Ok(())
}
fn origin(out: &mut BoundedBuf, o: Origin, f: &mut Fuel) -> Result<()> {
    for n in [u64::from(o.file), o.lo, o.hi, o.caller.unwrap_or(u64::MAX)] {
        number(out, n, f)?;
    }
    Ok(())
}

impl OriginPlacementMap {
    pub fn placement_bytes(&self, f: &mut Fuel) -> Result<Vec<u8>> {
        let mut out = BoundedBuf::new();
        for p in &self.placements {
            for n in [
                p.logical.unwrap_or_default(),
                u64::from(p.page),
                p.sequence,
                p.copy.unwrap_or_default(),
                u64::from(p.copy.is_some()),
                p.kind as u64,
            ] {
                number(&mut out, n, f)?;
            }
            for n in p.bounds.into_iter().chain(p.transform) {
                number(&mut out, n as u64, f)?;
            }
            blob(&mut out, p.atom_id.as_bytes(), f)?;
            blob(&mut out, p.text.as_bytes(), f)?;
        }
        Ok(out.into_vec())
    }

    pub fn bytes(&self, f: &mut Fuel) -> Result<Vec<u8>> {
        let mut out = BoundedBuf::new();
        number(&mut out, self.sources.files.len() as u64, f)?;
        for (&id, file) in &self.sources.files {
            number(&mut out, u64::from(id), f)?;
            blob(&mut out, file.path.as_bytes(), f)?;
            blob(&mut out, file.digest.as_bytes(), f)?;
            number(&mut out, file.size, f)?;
        }
        number(&mut out, self.sources.frames.len() as u64, f)?;
        for frame in &self.sources.frames {
            origin(&mut out, frame.call_site, f)?;
            origin(&mut out, frame.definition, f)?;
            number(&mut out, frame.args.len() as u64, f)?;
            for &arg in &frame.args {
                origin(&mut out, arg, f)?;
            }
        }
        number(&mut out, self.tokens.len() as u64, f)?;
        for (&id, token) in &self.tokens {
            number(&mut out, id, f)?;
            blob(&mut out, token.node.as_bytes(), f)?;
            number(&mut out, token.origins.len() as u64, f)?;
            for &o in &token.origins {
                origin(&mut out, o, f)?;
            }
            number(&mut out, u64::from(token.raw_math.is_some()), f)?;
            if let Some(s) = &token.raw_math {
                blob(&mut out, s.as_bytes(), f)?;
            }
            number(&mut out, token.sequences.len() as u64, f)?;
            for &n in &token.sequences {
                number(&mut out, n, f)?;
            }
        }
        blob(&mut out, &self.placement_bytes(f)?, f)?;
        Ok(out.into_vec())
    }
}
