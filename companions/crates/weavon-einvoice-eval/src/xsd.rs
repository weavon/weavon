use crate::{
    Error, Findings, Result, Severity,
    decimal::{Decimal, date, date_minutes},
    descriptor::Closure,
    nested,
    regex::Pattern,
    xml::{El, XS, XSI, ncname, space},
};
use core::cmp::Ordering;
use weavon_base::{BoundedVec as List, Fuel};

const BAD: Error = Error::Schema;
type Name<'a> = (&'a str, &'a str);
fn target(e: El<'_>) -> &str {
    e.doc.root().attr("targetNamespace").unwrap_or("")
}
fn name(e: El<'_>) -> Result<Name<'_>> {
    if let Some(r) = e.attr("ref") {
        return e.expand(r);
    }
    let default = if e.local() == "attribute" {
        "attributeFormDefault"
    } else {
        "elementFormDefault"
    };
    let form = e
        .attr("form")
        .or_else(|| e.doc.root().attr(default))
        .unwrap_or("unqualified");
    if !matches!(form, "qualified" | "unqualified") {
        return Err(BAD);
    }
    Ok((
        if e.parent == 1 || form == "qualified" {
            target(e)
        } else {
            ""
        },
        e.attr("name").ok_or(BAD)?,
    ))
}
fn kind(e: El<'_>) -> &str {
    match e.local_name() {
        "complexType" | "simpleType" => "type",
        k => k,
    }
}
fn particle(e: El<'_>) -> bool {
    matches!(e.local(), "element" | "choice" | "sequence" | "all")
}
fn occurs(e: El<'_>) -> Result<(usize, usize)> {
    let min = e
        .attr("minOccurs")
        .unwrap_or("1")
        .parse()
        .map_err(|_| BAD)?;
    let max = match e.attr("maxOccurs").unwrap_or("1") {
        "unbounded" => usize::MAX,
        n => n.parse().map_err(|_| BAD)?,
    };
    if min > max {
        return Err(BAD);
    }
    Ok((min, max))
}

type Key<'a> = (&'a str, Name<'a>);
struct Schema<'a> {
    globals: List<(Key<'a>, El<'a>)>,
    patterns: List<(El<'a>, Pattern)>,
}
#[derive(Clone, Copy)]
enum Type<'a> {
    Builtin(&'a str),
    Definition(El<'a>),
}
impl<'a> Schema<'a> {
    fn compile(files: &'a Closure, f: &mut Fuel) -> Result<Self> {
        let mut schema = Self {
            globals: List::new(),
            patterns: List::new(),
        };
        for root in files.roots() {
            if !root.is(XS, "schema") {
                return Err(BAD);
            }
            for e in root.children() {
                match e.local() {
                    "include" | "import" => {
                        let dest = files.target(e, f)?;
                        let expected = if e.local() == "include" {
                            target(e)
                        } else {
                            e.attr("namespace").unwrap_or("")
                        };
                        if !dest.is(XS, "schema") || target(dest) != expected {
                            return Err(BAD);
                        }
                    }
                    "annotation" => {}
                    "element" | "attribute" | "simpleType" | "complexType" => {
                        schema.globals.push(((kind(e), name(e)?), e), f)?;
                    }
                    _ => return Err(BAD),
                }
            }
        }
        let rounds = 1 + schema.globals.len().max(1).ilog2() as usize;
        for ((_, (uri, local)), _) in schema.globals.iter() {
            f.step(rounds.saturating_mul(uri.len() + local.len() + 1))?;
        }
        schema.globals.sort_unstable_by_key(|&(key, _)| key);
        if schema.globals.windows(2).any(|pair| pair[0].0 == pair[1].0) {
            return Err(BAD);
        }
        for root in files.roots() {
            let mut i = 1;
            while i < root.end {
                let e = root.doc.el(i);
                i += 1;
                if e.attribute {
                    continue;
                }
                f.step(1 + e.attrs.len())?;
                if e.uri != XS {
                    return Err(BAD);
                }
                match e.local() {
                    "annotation" => {
                        i = e.end;
                        continue;
                    }
                    "schema" | "include" | "import" | "complexContent" | "simpleContent"
                    | "complexType" | "simpleType" => {}
                    "attribute" | "element" => {
                        name(e)?;
                        if e.attr("ref").is_some() {
                            schema.deref(e, f)?;
                        }
                        if let Some(t) = e.attr("type") {
                            schema.lookup_type(e, t, f)?;
                        }
                        if e.attr("use")
                            .is_some_and(|s| !matches!(s, "required" | "optional" | "prohibited"))
                        {
                            return Err(BAD);
                        }
                    }
                    "sequence" | "choice" | "all" => {}
                    "extension" | "restriction" => {
                        schema.lookup_type(e, e.attr("base").ok_or(BAD)?, f)?;
                    }
                    "pattern" => schema.patterns.push(
                        (e, Pattern::compile(e.attr("value").ok_or(BAD)?, true, f)?),
                        f,
                    )?,
                    "enumeration" | "minLength" | "maxLength" | "length" | "totalDigits"
                    | "fractionDigits" | "minInclusive" | "maxInclusive" | "whiteSpace" => {
                        e.attr("value").ok_or(BAD)?;
                    }
                    _ => return Err(BAD),
                }
                if particle(e) {
                    occurs(e)?;
                }
                if e.attr("mixed") == Some("true")
                    || e.attr("nillable") == Some("true")
                    || e.attr("abstract") == Some("true")
                    || e.attr("substitutionGroup").is_some()
                {
                    return Err(BAD);
                }
            }
        }
        if !schema.globals.iter().any(|(_, e)| e.local() == "element") {
            return Err(BAD);
        }
        Ok(schema)
    }
    fn get(&self, k: &str, key: Name<'_>, f: &mut Fuel) -> Result<El<'a>> {
        let rounds = 1 + self.globals.len().max(1).ilog2() as usize;
        f.step(rounds.saturating_mul(key.0.len() + key.1.len() + 1))?;
        let index = self
            .globals
            .binary_search_by(|(entry, _)| entry.cmp(&(k, key)))
            .map_err(|_| BAD)?;
        Ok(self.globals[index].1)
    }
    fn deref(&self, e: El<'a>, f: &mut Fuel) -> Result<El<'a>> {
        if let Some(r) = e.attr("ref") {
            self.get(e.local(), e.expand(r)?, f)
        } else {
            Ok(e)
        }
    }
    fn lookup_type(&self, e: El<'a>, t: &'a str, f: &mut Fuel) -> Result<Type<'a>> {
        let key = e.expand(t)?;
        if key.0 == XS {
            if !matches!(
                key.1,
                "string"
                    | "normalizedString"
                    | "token"
                    | "decimal"
                    | "integer"
                    | "boolean"
                    | "date"
                    | "base64Binary"
                    | "anyURI"
                    | "ID"
            ) {
                return Err(BAD);
            }
            Ok(Type::Builtin(key.1))
        } else {
            Ok(Type::Definition(self.get("type", key, f)?))
        }
    }
    fn layers(&self, e: El<'a>, f: &mut Fuel) -> Result<(Option<&'a str>, List<El<'a>>)> {
        let mut layers = List::new();
        let mut ty = if let Some(t) = e.attr("type") {
            self.lookup_type(e, t, f)?
        } else if let Some(def) = e.children().find(|&n| kind(n) == "type") {
            Type::Definition(def)
        } else if e.local() == "attribute" {
            Type::Builtin("string")
        } else {
            return Err(BAD);
        };
        let base = loop {
            let def = match ty {
                Type::Builtin(t) => break Some(t),
                Type::Definition(d) => d,
            };
            f.step(1 + def.children.len())?;
            if layers.len() >= 64 {
                return Err(BAD);
            }
            let body = def
                .children()
                .find(|n| matches!(n.local(), "simpleContent" | "complexContent"))
                .unwrap_or(def);
            if let Some(derived) = body
                .children()
                .find(|n| matches!(n.local(), "extension" | "restriction"))
            {
                layers.push(derived, f)?;
                ty = self.lookup_type(derived, derived.attr("base").ok_or(BAD)?, f)?;
            } else {
                if def.local() != "complexType" || body.id != def.id {
                    return Err(BAD);
                }
                layers.push(def, f)?;
                break None;
            }
        };
        layers.reverse();
        Ok((base, layers))
    }
}

fn base64_len(s: &str) -> Option<usize> {
    let mut n = 0;
    let mut pad = 0;
    let mut last = 0;
    for c in s.bytes().filter(|&c| c != b' ') {
        n += 1;
        if c == b'=' {
            pad += 1;
            continue;
        }
        if pad != 0 {
            return None;
        }
        last = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
    }
    if n % 4 != 0 || pad > 2 || pad == 1 && last % 4 != 0 || pad == 2 && last % 16 != 0 {
        return None;
    }
    Some(n / 4 * 3 - pad)
}
fn normalize<'a>(s: &'a str, mode: &str, f: &mut Fuel) -> Result<alloc::borrow::Cow<'a, str>> {
    use alloc::borrow::Cow;
    f.step(s.len())?;
    if mode == "preserve" {
        return Ok(Cow::Borrowed(s));
    }
    if mode != "replace" && mode != "collapse" {
        return Err(BAD);
    }
    let mut bytes = weavon_base::BoundedBuf::new();
    bytes.try_reserve_exact(s.len(), f)?;
    let mut gap = false;
    for b in s.bytes() {
        if space(b as char) {
            if mode == "replace" {
                bytes.push(b' ', f)?
            } else {
                gap = !bytes.is_empty()
            }
        } else {
            if gap {
                bytes.push(b' ', f)?;
                gap = false
            }
            bytes.push(b, f)?;
        }
    }
    Ok(Cow::Owned(
        alloc::string::String::from_utf8(bytes.into_vec()).map_err(|_| BAD)?,
    ))
}
struct Check<'a, 's, 'out, 'doc> {
    schema: &'s Schema<'a>,
    out: &'out mut Findings<'doc>,
    ids: List<usize>,
}
impl<'a> Check<'a, '_, '_, '_> {
    fn fail(&mut self, id: usize, rule: &str, f: &mut Fuel) -> Result<()> {
        self.out.emit(
            id,
            rule,
            "The value or structure violates the invoice schema.",
            Severity::Error,
            f,
        )
    }
    fn simple(&mut self, id: usize, base: &str, layers: &[El<'a>], f: &mut Fuel) -> Result<()> {
        let doc = self.out.doc;
        let mut mode = match base {
            "string" => "preserve",
            "normalizedString" => "replace",
            _ => "collapse",
        };
        for &layer in layers {
            f.step(layer.children.len())?;
            for n in layer.children().filter(|n| n.local() == "whiteSpace") {
                mode = n.attr("value").ok_or(BAD)?
            }
        }
        let value = normalize(doc.text(id), mode, f)?;
        let s = value.as_ref();
        let mut len = s.chars().count();
        let mut num = None;
        let ok = match base {
            "decimal" | "integer" => {
                num = Decimal::read(s);
                num.is_some() && (base == "decimal" || !s.contains('.'))
            }
            "date" => date(s),
            "boolean" => matches!(s, "true" | "false" | "0" | "1"),
            "base64Binary" => {
                if let Some(n) = base64_len(s) {
                    len = n;
                    true
                } else {
                    false
                }
            }
            "ID" => {
                let mut unique = ncname(s);
                for &other in self.ids.iter() {
                    f.step(doc.text(other).len() + 1)?;
                    if doc.text(other).trim_matches(space) == s {
                        unique = false
                    }
                }
                self.ids.push(id, f)?;
                unique
            }
            "anyURI" => !s.chars().any(char::is_control),
            "string" | "normalizedString" | "token" => true,
            _ => return Err(BAD),
        };
        if !ok {
            return self.fail(id, "XSD-TYPE", f);
        }
        for &layer in layers {
            let mut enumeration = None;
            let mut pattern = None;
            for facet in layer.children() {
                if matches!(facet.local(), "annotation" | "attribute") {
                    continue;
                }
                let v = facet.attr("value").ok_or(BAD)?;
                let count = || v.parse::<usize>().map_err(|_| BAD);
                f.step(1 + s.len() + v.len())?;
                let ok = match facet.local() {
                    "whiteSpace" => true,
                    "enumeration" => {
                        let v = normalize(v, mode, f)?;
                        let hit = if let Some(n) = num {
                            n == Decimal::read(&v).ok_or(BAD)?
                        } else if base == "boolean" {
                            matches!(s, "1" | "true") == matches!(v.as_ref(), "1" | "true")
                        } else {
                            s == v
                        };
                        *enumeration.get_or_insert(false) |= hit;
                        true
                    }
                    "pattern" => {
                        f.step(self.schema.patterns.len())?;
                        let (_, p) = self
                            .schema
                            .patterns
                            .iter()
                            .find(|(n, _)| core::ptr::eq(n.doc, facet.doc) && n.id == facet.id)
                            .ok_or(BAD)?;
                        *pattern.get_or_insert(false) |= p.full(s, f)?;
                        true
                    }
                    "length" => len == count()?,
                    "minLength" => len >= count()?,
                    "maxLength" => len <= count()?,
                    "totalDigits" => num.ok_or(BAD)?.digits() <= count()?,
                    "fractionDigits" => num.ok_or(BAD)?.places() <= count()?,
                    "minInclusive" | "maxInclusive" => {
                        let cmp = if base == "date" {
                            date_minutes(s)?.cmp(&date_minutes(v)?)
                        } else {
                            num.ok_or(BAD)?.compare(Decimal::read(v).ok_or(BAD)?)
                        };
                        if facet.local() == "minInclusive" {
                            cmp != Ordering::Less
                        } else {
                            cmp != Ordering::Greater
                        }
                    }
                    _ => return Err(BAD),
                };
                if !ok {
                    self.fail(id, facet.local(), f)?
                }
            }
            if enumeration == Some(false) {
                self.fail(id, "enumeration", f)?
            }
            if pattern == Some(false) {
                self.fail(id, "pattern", f)?
            }
        }
        Ok(())
    }

    fn attributes(&mut self, id: usize, layers: &[El<'a>], f: &mut Fuel) -> Result<()> {
        let doc = self.out.doc;
        let mut known = List::new();
        for &layer in layers.iter().rev() {
            f.step(1 + layer.children.len())?;
            for a in layer.children().filter(|n| n.local() == "attribute") {
                let key = name(a)?;
                f.step(1 + known.len() + doc[id].attrs.len())?;
                if known.contains(&key) {
                    continue;
                }
                known.push(key, f)?;
                let found = doc[id].attrs.iter().find(|&&i| doc[i].is(key.0, key.1));
                match (found, a.attr("use")) {
                    (None, Some("required")) => self.fail(id, "XSD-REQUIRED", f)?,
                    (Some(&i), Some("prohibited")) => self.fail(i, "XSD-PROHIBITED", f)?,
                    (Some(&i), _) => {
                        let def = self.schema.deref(a, f)?;
                        let (base, chain) = self.schema.layers(def, f)?;
                        self.simple(i, base.ok_or(BAD)?, &chain, f)?;
                        if a.attr("fixed")
                            .or_else(|| def.attr("fixed"))
                            .is_some_and(|v| doc.text(i) != v)
                        {
                            self.fail(i, "XSD-FIXED", f)?
                        }
                    }
                    _ => {}
                }
            }
        }
        for &i in doc[id].attrs.iter() {
            f.step(known.len() + 1)?;
            let n = &doc[i];
            if !(known.contains(&(n.uri.as_str(), n.local()))
                || n.uri == XSI
                    && matches!(n.local(), "schemaLocation" | "noNamespaceSchemaLocation"))
            {
                self.fail(i, "XSD-ATTRIBUTE", f)?
            }
        }
        Ok(())
    }
    fn element(&mut self, id: usize, e: El<'a>, f: &mut Fuel) -> Result<()> {
        let doc = self.out.doc;
        let e = self.schema.deref(e, f)?;
        let (base, layers) = self.schema.layers(e, f)?;
        self.attributes(id, &layers, f)?;
        if e.attr("fixed").is_some_and(|v| doc.text(id) != v) {
            self.fail(id, "XSD-FIXED", f)?
        }
        let mut pos = 0;
        if let Some(base) = base {
            self.simple(id, base, &layers, f)?;
        } else {
            if doc[id].nonwhite {
                self.fail(id, "XSD-TEXT", f)?
            }
            for layer in layers.iter() {
                for part in layer.children().filter(|&e| particle(e)) {
                    self.consume(part, id, &mut pos, f)?;
                }
            }
        }
        for &extra in &doc[id].children[pos..] {
            self.fail(extra, "XSD-UNEXPECTED", f)?
        }
        Ok(())
    }
    fn starts(&self, e: El<'a>, next: Option<usize>, f: &mut Fuel) -> Result<bool> {
        nested(f, |f| {
            let Some(i) = next else { return Ok(false) };
            if e.local() == "element" {
                let (u, l) = name(e)?;
                return Ok(self.out.doc[i].is(u, l));
            }
            for child in e.children().filter(|&c| particle(c)) {
                if self.starts(child, next, f)? {
                    return Ok(true);
                }
                if e.local() == "sequence" && !nullable(child, f)? {
                    break;
                }
            }
            Ok(false)
        })
    }
    fn consume(&mut self, e: El<'a>, parent: usize, pos: &mut usize, f: &mut Fuel) -> Result<()> {
        nested(f, |f| {
            let children = &self.out.doc[parent].children;
            let (min, max) = occurs(e)?;
            let mut count = 0;
            while count < max {
                let before = *pos;
                let next = children.get(before).copied();
                if count >= min && !self.starts(e, next, f)? {
                    break;
                }
                match e.local() {
                    "element" => {
                        if !self.starts(e, next, f)? {
                            break;
                        }
                        self.element(children[before], e, f)?;
                        *pos += 1;
                    }
                    "sequence" => {
                        for part in e.children().filter(|&c| particle(c)) {
                            self.consume(part, parent, pos, f)?
                        }
                    }
                    "choice" => {
                        let mut matched = false;
                        for part in e.children().filter(|&c| particle(c)) {
                            if self.starts(part, next, f)? {
                                self.consume(part, parent, pos, f)?;
                                matched = true;
                                break;
                            }
                        }
                        if !matched {
                            break;
                        }
                    }
                    "all" => {
                        let mut seen = List::new();
                        while let Some(&i) = children.get(*pos) {
                            let mut matched = false;
                            for part in e.children().filter(|&c| particle(c)) {
                                f.step(1 + seen.len())?;
                                if !seen.contains(&part.id)
                                    && self.starts(part, Some(i), f)?
                                    && occurs(part)?.1 > 0
                                {
                                    seen.push(part.id, f)?;
                                    self.consume(part, parent, pos, f)?;
                                    matched = true;
                                    break;
                                }
                            }
                            if !matched {
                                break;
                            }
                        }
                        for part in e.children().filter(|&c| particle(c)) {
                            f.step(1 + seen.len())?;
                            if !seen.contains(&part.id) && occurs(part)?.0 != 0 {
                                self.fail(parent, "XSD-MISSING", f)?
                            }
                        }
                    }
                    _ => return Err(BAD),
                }
                count += 1;
                if before == *pos {
                    break;
                }
            }
            if count < min && !nullable(e, f)? {
                self.fail(parent, "XSD-MISSING", f)?
            }
            Ok(())
        })
    }
}
fn nullable(e: El<'_>, f: &mut Fuel) -> Result<bool> {
    nested(f, |f| {
        if occurs(e)?.0 == 0 {
            return Ok(true);
        }
        if e.local() == "element" {
            return Ok(false);
        }
        let choice = e.local() == "choice";
        for part in e.children().filter(|&c| particle(c)) {
            if nullable(part, f)? == choice {
                return Ok(choice);
            }
        }
        Ok(!choice)
    })
}
pub fn validate(files: &Closure, out: &mut Findings<'_>, f: &mut Fuel) -> Result<()> {
    let schema = Schema::compile(files, f)?;
    let root = out.doc.root();
    let decl = schema.get("element", (&root.uri, root.local()), f)?;
    Check {
        schema: &schema,
        out,
        ids: List::new(),
    }
    .element(1, decl, f)
}
