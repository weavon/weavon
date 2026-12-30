//! Optional content. A layer can be off when the document opens.
use super::*;

const DEPTH: usize = 16;

/// The states of the default configuration.
#[derive(Default)]
pub(super) struct Layers {
    base_off: bool,
    on: BTreeSet<usize>,
    off: BTreeSet<usize>,
}

/// The references of an array, or one reference that stands for itself.
fn groups<'a>(pdf: &mut Pdf<'a>, list: &'a [u8], f: &mut Fuel) -> Result<Vec<usize>> {
    let value = pdf.resolve(list, f)?;
    if !value.starts_with(b"[") {
        return Ok(vec![object_id(list)?]);
    }
    f.reserve(value.len() * 2)?;
    let mut t = Tokens(value);
    t.pop()?;
    let mut ids = Vec::new();
    while !t.take(b"]") {
        match t.value(0)? {
            b"null" => {}
            v => ids.push(object_id(v)?),
        }
    }
    Ok(ids)
}

impl Layers {
    pub fn of<'a>(pdf: &mut Pdf<'a>, root: &'a [u8], f: &mut Fuel) -> Result<Self> {
        let mut new = Self::default();
        let Some(all) = pdf.get(root, b"/OCProperties", f)? else {
            return Ok(new);
        };
        let Some(config) = pdf.get(all, b"/D", f)? else {
            return Ok(new);
        };
        new.base_off = pdf.get(config, b"/BaseState", f)? == Some(b"/OFF");
        for (key, set) in [(b"/ON".as_slice(), &mut new.on), (b"/OFF", &mut new.off)] {
            if let Some(list) = get(config, key)? {
                set.extend(groups(pdf, list, f)?);
            }
        }
        let Some(rules) = pdf.get(config, b"/AS", f)? else {
            return Ok(new);
        };
        let mut rules = Tokens(rules);
        if !rules.take(b"[") {
            return Ok(new);
        }
        while !rules.take(b"]") {
            let rule = pdf.resolve(rules.value(0)?, f)?;
            if !rule.starts_with(b"<<") || pdf.get(rule, b"/Event", f)? != Some(b"/View") {
                continue;
            }
            let Some(list) = pdf.get(rule, b"/Category", f)? else {
                continue;
            };
            let mut categories = Tokens(list);
            if categories.take(b"[")
                && categories.take(b"/View")
                && categories.take(b"]")
                && let Some(list) = get(rule, b"/OCGs")?
            {
                let mut entries = Tokens(pdf.resolve(list, f)?);
                if entries.take(b"[") {
                    while !entries.take(b"]") {
                        new.apply_view(pdf, entries.value(0)?, f)?;
                    }
                } else {
                    new.apply_view(pdf, list, f)?;
                }
            }
        }
        Ok(new)
    }

    fn apply_view<'a>(&mut self, pdf: &mut Pdf<'a>, entry: &'a [u8], f: &mut Fuel) -> Result<()> {
        let Ok(id) = object_id(entry) else {
            return Ok(());
        };
        let group = pdf.resolve(entry, f)?;
        if group.starts_with(b"<<")
            && let Some(usage) = pdf.get(group, b"/Usage", f)?
            && usage.starts_with(b"<<")
            && let Some(view) = pdf.get(usage, b"/View", f)?
            && view.starts_with(b"<<")
        {
            match pdf.get(view, b"/ViewState", f)? {
                Some(b"/ON") => {
                    self.off.remove(&id);
                    self.on.insert(id);
                }
                Some(b"/OFF") => {
                    self.on.remove(&id);
                    self.off.insert(id);
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn is_on(&self, group: usize) -> bool {
        (!self.base_off || self.on.contains(&group)) && !self.off.contains(&group)
    }

    /// Whether the default configuration hides the content of a group or a membership.
    pub fn hides<'a>(&self, pdf: &mut Pdf<'a>, layer: &'a [u8], f: &mut Fuel) -> Result<bool> {
        let dict = pdf.resolve(layer, f)?;
        if pdf.get(dict, b"/Type", f)? != Some(b"/OCMD") {
            return Ok(!self.is_on(object_id(layer)?));
        }
        if let Some(rule) = pdf.get(dict, b"/VE", f)? {
            return Ok(!self.holds(pdf, rule, 0, f)?);
        }
        let Some(list) = get(dict, b"/OCGs")? else {
            return Ok(false);
        };
        let states = Vec::from_iter(groups(pdf, list, f)?.into_iter().map(|id| self.is_on(id)));
        let shown = match pdf.get(dict, b"/P", f)? {
            Some(b"/AllOn") => !states.contains(&false),
            Some(b"/AllOff") => !states.contains(&true),
            Some(b"/AnyOff") => states.contains(&false),
            _ => states.contains(&true),
        };
        Ok(!shown && !states.is_empty())
    }

    /// Evaluate a visibility expression.
    fn holds<'a>(
        &self,
        pdf: &mut Pdf<'a>,
        rule: &'a [u8],
        depth: usize,
        f: &mut Fuel,
    ) -> Result<bool> {
        if depth > DEPTH {
            return Err(Limit);
        }
        let mut t = Tokens(rule);
        check(t.pop()? == b"[")?;
        let operator = t.pop()?;
        let mut parts = Vec::new();
        while !t.take(b"]") {
            let part = t.value(0)?;
            let value = pdf.resolve(part, f)?;
            parts.push(if value.starts_with(b"[") {
                self.holds(pdf, value, depth + 1, f)?
            } else {
                self.is_on(object_id(part)?)
            });
        }
        match operator {
            b"/And" => Ok(!parts.contains(&false)),
            b"/Or" => Ok(parts.contains(&true)),
            b"/Not" => Ok(parts == [false]),
            _ => Err(Invalid),
        }
    }
}
