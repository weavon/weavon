use crate::*;
use Error::{Invalid, MissingEvidence};
use weavon_ixbrl::{Calculations, Document, Filing, NumberGraph};
use weavon_resolve::{Locator, Part};

pub trait Host {
    fn support_span(
        &mut self,
        _edition: Revision<'_>,
        _support: Digest32,
        _f: &mut Fuel,
    ) -> Result<Option<std::ops::Range<usize>>> {
        Ok(None)
    }
    fn authenticate(&mut self, decision: &Decision, f: &mut Fuel) -> Result<()>;
    fn interpret(&mut self, id: &str, text: &str, f: &mut Fuel) -> Result<Value>;
    fn extracted(
        &mut self,
        _revision: Revision<'_>,
        _site: &Site,
        _f: &mut Fuel,
    ) -> Result<Option<String>> {
        Ok(None)
    }
    fn verify_pdf(
        &mut self,
        source: &str,
        output: &str,
        candidate: &Snapshot,
        f: &mut Fuel,
    ) -> Result<()>;
    fn render_pdf(&mut self, p: Projection<'_>, f: &mut Fuel) -> Result<Vec<u8>>;
}

pub struct Native<H> {
    pub host: H,
    pub sites: BTreeMap<String, Site>,
    pub derivations: Derivations,
}

pub fn display(node: &Node) -> Result<String> {
    Ok(match &node.value {
        Value::Number(x) => weavon_resolve::Decimal::new(*x, node.site.scale.into())
            .ok_or(Invalid)?
            .to_string(),
        Value::Claim { text, .. } | Value::Citation { text, .. } => text.clone(),
        Value::Test(t) => format!(
            "{} p={}/{} CI=[{},{}]",
            t.direction.name(),
            t.num,
            t.den,
            weavon_resolve::Decimal::new(t.ci_low, node.site.scale.into()).ok_or(Invalid)?,
            weavon_resolve::Decimal::new(t.ci_high, node.site.scale.into()).ok_or(Invalid)?
        ),
        Value::Unavailable => return Err(Error::Reanalyze),
    })
}

pub(crate) fn split_run(locator: &str) -> Result<(&str, Option<usize>)> {
    let Some((_, part)) = locator.split_once('#') else {
        return Err(Invalid);
    };
    let Some((prefix_part, tail)) = part.rsplit_once("/r") else {
        return Ok((locator, None));
    };
    let looks_like_block = prefix_part.starts_with('b')
        || (prefix_part.starts_with('p') && prefix_part.contains("/b"));
    if !looks_like_block {
        return Ok((locator, None));
    }
    if tail.is_empty() || tail.starts_with('0') || !tail.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Invalid);
    }
    let index = tail.parse::<u32>().map_err(|_| Invalid)?;
    if index == 0 {
        return Err(Invalid);
    }
    let base_len = locator.len() - tail.len() - 2;
    Ok((&locator[..base_len], Some(index as usize - 1)))
}

pub(crate) fn base_locator(locator: &str) -> Result<&str> {
    Ok(split_run(locator)?.0)
}

pub(crate) fn page_block_and_run(site: &Site) -> Result<(usize, usize, Option<usize>)> {
    let (base, run) = split_run(&site.locator)?;
    let loc: Locator = base.parse().map_err(|_| Invalid)?;
    match loc.part() {
        Part::Block(i) => Ok((0, i.get() as usize - 1, run)),
        Part::PageBlock(p, i) => Ok((p.get() as usize - 1, i.get() as usize - 1, run)),
        Part::Page(p) if run.is_none() => Ok((p.get() as usize - 1, 0, None)),
        _ => Err(MissingEvidence),
    }
}

pub(crate) fn page_block(site: &Site) -> Result<(usize, usize)> {
    let (p, b, run) = page_block_and_run(site)?;
    if run.is_some() {
        return Err(MissingEvidence);
    }
    Ok((p, b))
}

pub(crate) fn block_and_run(site: &Site) -> Result<(usize, Option<usize>)> {
    let (0, i, run) = page_block_and_run(site)? else {
        return Err(MissingEvidence);
    };
    Ok((i, run))
}

pub(crate) fn block(site: &Site) -> Result<usize> {
    let (i, run) = block_and_run(site)?;
    if run.is_some() {
        return Err(MissingEvidence);
    }
    Ok(i)
}
fn filing(
    s: &Snapshot,
    file: &str,
    fields: &[(&String, &Site)],
    inv: &mut Inventory,
    f: &mut Fuel,
) -> Result<()> {
    let bytes = s.bytes(file)?;
    if bytes.len() > 4_194_304 {
        return Err(Invalid);
    }
    f.reserve(65536 + bytes.len() * 64)?;
    f.step(bytes.len() * 32)?;
    let doc = Document::new(file, bytes).map_err(|_| Invalid)?;
    let filing = Filing::read(&[doc]).map_err(|_| MissingEvidence)?;
    let calculations = Calculations::read(&[doc]).map_err(|_| MissingEvidence)?;
    let graph = NumberGraph::check(&filing, &calculations).map_err(|_| MissingEvidence)?;
    if !filing.rejected().is_empty() || !graph.unbound().is_empty() || !graph.findings().is_empty()
    {
        return Err(MissingEvidence);
    }
    let mut identities = std::collections::HashSet::new();
    for &(id, site) in fields {
        let pos = block(site)?;
        let fact = filing.facts().get(pos).ok_or(MissingEvidence)?;
        let unit = filing.unit(fact).ok_or(MissingEvidence)?;
        let context = filing.context(fact).ok_or(MissingEvidence)?;
        if site.kind != Kind::IxbrlFact
            || fact.ordinal != pos + 1
            || unit.numerator.len() != 1
            || !unit.denominator.is_empty()
            || unit.numerator[0].local() != site.unit_id
            || !identities.insert((&fact.concept, context, unit, &fact.target))
        {
            return Err(MissingEvidence);
        }
        let d = fact.reading.as_ref().map_err(|_| MissingEvidence)?.value;
        let power = i16::try_from(d.exponent())
            .map_err(|_| Invalid)?
            .checked_sub(site.scale.into())
            .ok_or(Invalid)?;
        let x = ratio(d.units(), 1, power)?;
        inv.raw_text.insert(id.clone(), fact.raw_text.clone());
        inv.nodes.insert(
            id.clone(),
            Node {
                site: site.clone(),
                value: Value::Number(x),
            },
        );
    }
    Ok(())
}

fn tex_span(bytes: &[u8], site: &Site, f: &mut Fuel) -> Result<std::ops::Range<usize>> {
    f.step(bytes.len())?;
    let text = std::str::from_utf8(bytes).map_err(|_| Invalid)?;
    let mut start = 0;
    let at = block(site)?;
    for (i, line) in text.split_inclusive('\n').enumerate() {
        if i == at {
            let line = line.trim_end_matches(['\r', '\n']);
            if let Some((definition, value)) =
                line.strip_suffix('}').and_then(|v| v.rsplit_once('{'))
            {
                let name = definition
                    .strip_prefix(r"\newcommand{\")
                    .and_then(|n| n.strip_suffix('}'))
                    .ok_or(Invalid)?;
                if name.is_empty() || !name.bytes().all(|c| c.is_ascii_alphabetic()) {
                    return Err(Invalid);
                }
                let offset = start + definition.len() + 1;
                return Ok(offset..offset + value.len());
            }
            return Ok(start..start + line.len());
        }
        start += line.len();
    }
    Err(MissingEvidence)
}

impl Inventory {
    pub(crate) fn read_text(
        &mut self,
        id: &str,
        site: &Site,
        raw: &str,
        host: &mut dyn Host,
        f: &mut Fuel,
    ) -> Result<()> {
        f.reserve(raw.len().saturating_mul(2))?;
        let value = if site.kind.numeric() {
            Value::Number(number::printed(raw, site)?)
        } else {
            host.interpret(id, raw, f)?
        };
        let node = Node {
            site: site.clone(),
            value,
        };
        if site.kind.numeric() {
            self.raw_text.insert(id.into(), raw.into());
        } else if !(site.kind == Kind::StatisticalAssertion && node.value == Value::Unavailable)
            && display(&node)? != raw
        {
            return Err(Error::Reanalyze);
        }
        self.nodes.insert(id.into(), node);
        Ok(())
    }
}

impl<H: Host> Formats for Native<H> {
    fn support_span(
        &mut self,
        edition: Revision<'_>,
        support: Digest32,
        f: &mut Fuel,
    ) -> Result<Option<std::ops::Range<usize>>> {
        self.host.support_span(edition, support, f)
    }
    fn inventory(&mut self, s: &Snapshot, f: &mut Fuel) -> Result<Inventory> {
        if self.sites.len() > 100_000 || self.derivations.len() > 1_000_000 {
            return Err(Invalid);
        }
        f.reserve(self.sites.len() * 2048 + self.derivations.len() * 512)?;
        let mut groups = BTreeMap::<&str, Vec<(&String, &Site)>>::new();
        for (id, site) in &self.sites {
            if !graph::item(id) || site.locator.len() > 1024 || site.unit_id.len() > 128 {
                return Err(Invalid);
            }
            if let Kind::Formula(raw) = &site.kind
                && raw.len() > 8192
            {
                return Err(Invalid);
            }
            groups.entry(site.file()).or_default().push((id, site));
        }
        for name in s.present() {
            if name.ends_with(".xlsx") || name.ends_with(".pptx") || name.ends_with(".docx") {
                groups.entry(name).or_default();
            }
        }
        let mut inv = Inventory {
            nodes: Nodes::new(),
            raw_text: BTreeMap::new(),
            derivations: self.derivations.clone(),
            uncached_formulas: BTreeSet::new(),
        };
        for (file, fields) in groups {
            let bytes = s.bytes(file)?;
            match file.rsplit_once('.').ok_or(Invalid)?.1 {
                "xlsx" | "docx" | "pptx" => office::read(
                    s.revision(file)?,
                    bytes,
                    &fields,
                    &mut self.host,
                    &mut inv,
                    f,
                )?,
                "xhtml" => filing(s, file, &fields, &mut inv, f)?,
                "tex" | "md" => {
                    for (id, site) in fields {
                        let span = tex_span(bytes, site, f)?;
                        let raw = std::str::from_utf8(&bytes[span]).map_err(|_| Invalid)?;
                        inv.read_text(id, site, raw, &mut self.host, f)?;
                    }
                }
                "pdf" => {
                    let mut document = None;
                    let mut pages = BTreeMap::new();
                    for (id, site) in fields {
                        let raw = match self.host.extracted(s.revision(file)?, site, f)? {
                            Some(text) => text,
                            None => {
                                let (index, i) = page_block(site)?;
                                let pdf = match &document {
                                    Some(doc) => doc,
                                    None => document.insert(pdf::Pdf::open(bytes, f)?),
                                };
                                let figure = match pages.entry(index) {
                                    std::collections::btree_map::Entry::Vacant(v) => {
                                        v.insert(pdf.page(index, f)?)
                                    }
                                    std::collections::btree_map::Entry::Occupied(o) => o.into_mut(),
                                };
                                figure.text.get(i).ok_or(MissingEvidence)?.text.clone()
                            }
                        };
                        inv.read_text(id, site, &raw, &mut self.host, f)?;
                    }
                }
                _ => return Err(Invalid),
            }
        }
        Ok(inv)
    }

    fn rewrite(&mut self, p: Projection<'_>, f: &mut Fuel) -> Result<Vec<u8>> {
        let bytes = p.base.bytes(p.file)?;
        match p.file.rsplit_once('.').ok_or(Invalid)?.1 {
            "xlsx" | "docx" | "pptx" => office::write(bytes, &p, f),
            "pdf" => self.host.render_pdf(p, f),
            "tex" | "md" => {
                let mut edits = Vec::new();
                for (id, n) in p.after {
                    if n.site.file() == p.file && n != &p.before[id] {
                        edits.push((tex_span(bytes, &n.site, f)?, p.replacement(id)?));
                    }
                }
                edits.sort_by_key(|(span, _)| span.start);
                let mut out = weavon_base::BoundedBuf::new();
                let mut start = 0;
                for (span, new) in edits {
                    out.extend_from_slice(bytes.get(start..span.start).ok_or(Error::Alias)?, f)?;
                    out.extend_from_slice(new.as_bytes(), f)?;
                    start = span.end;
                }
                out.extend_from_slice(&bytes[start..], f)?;
                Ok(out.into_vec())
            }
            _ => Err(Error::ReadOnly),
        }
    }
    fn verify_derived(
        &mut self,
        source: &str,
        output: &str,
        candidate: &Snapshot,
        f: &mut Fuel,
    ) -> Result<()> {
        self.host.verify_pdf(source, output, candidate, f)
    }
    fn authenticate(&mut self, d: &Decision, f: &mut Fuel) -> Result<()> {
        self.host.authenticate(d, f)
    }
}
