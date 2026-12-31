use super::*;
use crate::{decimal::date, regex::Pattern, xml::space};
use weavon_base::BoundedBuf;

fn text(s: &str, f: &mut Fuel) -> Result<Seq> {
    one(Item::text(s, f)?, f)
}
fn output(buf: BoundedBuf, f: &mut Fuel) -> Result<Seq> {
    f.reserve(48)?;
    one(
        Item::Text(Rc::new(String::from_utf8(buf.into_vec()).map_err(|_| BAD)?)),
        f,
    )
}
fn string<'a>(s: &'a [Item], doc: &'a Doc, f: &mut Fuel) -> Result<Cow<'a, str>> {
    if s.is_empty() {
        Ok(Cow::Borrowed(""))
    } else {
        single(s)?.string(doc, f)
    }
}
pub(super) fn call(name: &str, args: &[Seq], doc: &Doc, ctx: &Focus, f: &mut Fuel) -> Result<Seq> {
    let a = args
        .first()
        .map_or_else(|| core::slice::from_ref(&ctx.item), |s| &s[..]);
    let num = |i: usize, f: &mut Fuel| single(&args[i])?.num(doc, f);
    let s = |i: usize, f: &mut Fuel| string(&args[i], doc, f);
    match name {
        "current" => one(Item::Node(ctx.current), f),
        "true" | "false" => boolean(name == "true", f),
        "position" => number(Num::int(ctx.pos), f),
        "last" => number(Num::int(ctx.size), f),
        "count" => number(Num::int(a.len()), f),
        "exists" | "empty" => boolean(a.is_empty() == (name == "empty"), f),
        "not" | "boolean" => boolean(truth(a)? == (name == "boolean"), f),
        "local-name" | "namespace-uri" | "name" => {
            if a.is_empty() {
                return text("", f);
            }
            let n = &doc[single(a)?.node()?];
            text(
                match name {
                    "local-name" => n.local(),
                    "namespace-uri" => &n.uri,
                    _ => &n.name,
                },
                f,
            )
        }
        "distinct-values" => {
            let mut out = Seq::new();
            'outer: for item in a {
                for prev in out.iter() {
                    if compare("=", prev, item, doc, f)? {
                        continue 'outer;
                    }
                }
                let v = match item {
                    Item::Node(i) => Item::text(doc.text(*i), f)?,
                    other => other.clone(),
                };
                out.push(v, f)?;
            }
            Ok(out)
        }
        "min" | "max" | "sum" => {
            if a.is_empty() {
                if name != "sum" {
                    return Ok(Seq::new());
                }
                if args.len() == 2 {
                    return match &args[1][..] {
                        [] => Ok(Seq::new()),
                        [x] => one(x.clone(), f),
                        _ => Err(BAD),
                    };
                }
                return number(Num::ZERO, f);
            }
            f.step(a.len())?;
            let mut result = a[0].num(doc, f)?;
            for x in &a[1..] {
                let n = x.num(doc, f)?;
                if name == "sum" {
                    result = result.add(n)?
                } else if (result.compare(n) == Ordering::Less) == (name == "max") {
                    result = n
                }
            }
            number(result, f)
        }
        "number" => {
            if a.is_empty() {
                return one(Item::Nan, f);
            }
            one(single(a)?.to_number(doc, f)?, f)
        }
        "round" | "round-half-to-even" | "abs" | "floor" | "ceiling" | "xs:decimal"
        | "xs:integer" | "xs:date" => {
            if a.is_empty() {
                return Ok(Seq::new());
            }
            if name == "xs:date" {
                let v = string(a, doc, f)?;
                let v = v.trim_matches(space);
                if !date(v) {
                    return Err(BAD);
                }
                f.reserve(48)?;
                return one(Item::Date(Rc::new(copy(v, f)?)), f);
            }
            let n = num(0, f)?;
            let v = match name {
                "xs:integer" => {
                    if !matches!(a[0], Item::Number(_) | Item::Bool(_))
                        && string(a, doc, f)?.contains('.')
                    {
                        return Err(BAD);
                    }
                    n.trunc()
                }
                "xs:decimal" => n,
                "abs" => n.abs(),
                "floor" => n.floor(),
                "ceiling" => n.neg().floor().neg(),
                _ => n.round(
                    if args.len() > 1 {
                        num(1, f)?.integer()?
                    } else {
                        0
                    },
                    name == "round-half-to-even",
                )?,
            };
            number(v, f)
        }
        "concat" => {
            let mut buf = BoundedBuf::new();
            for seq in args {
                buf.extend_from_slice(string(seq, doc, f)?.as_bytes(), f)?
            }
            output(buf, f)
        }
        _ => {
            let input = string(a, doc, f)?;
            let v = input.as_ref();
            match name {
                "string" => text(v, f),
                "string-length" => number(Num::int(v.chars().count()), f),
                "normalize-space" => {
                    let mut buf = BoundedBuf::new();
                    for part in v.split(space).filter(|s| !s.is_empty()) {
                        if !buf.is_empty() {
                            buf.push(b' ', f)?
                        }
                        buf.extend_from_slice(part.as_bytes(), f)?;
                    }
                    output(buf, f)
                }
                "upper-case" | "lower-case" => {
                    let mut buf = BoundedBuf::new();
                    for c in v.chars() {
                        if name == "upper-case" {
                            for x in c.to_uppercase() {
                                buf.extend_from_slice(x.encode_utf8(&mut [0; 4]).as_bytes(), f)?
                            }
                        } else {
                            for x in c.to_lowercase() {
                                buf.extend_from_slice(x.encode_utf8(&mut [0; 4]).as_bytes(), f)?
                            }
                        }
                    }
                    output(buf, f)
                }
                "contains" => boolean(v.contains(s(1, f)?.as_ref()), f),
                "starts-with" => boolean(v.starts_with(s(1, f)?.as_ref()), f),
                "ends-with" => boolean(v.ends_with(s(1, f)?.as_ref()), f),
                "substring-before" | "substring-after" => {
                    let pair = v.split_once(s(1, f)?.as_ref()).unwrap_or(("", ""));
                    text(
                        if name == "substring-before" {
                            pair.0
                        } else {
                            pair.1
                        },
                        f,
                    )
                }
                "substring" => {
                    let start = num(1, f)?.round(0, false)?.integer()?;
                    let end = if args.len() == 3 {
                        start.saturating_add(num(2, f)?.round(0, false)?.integer()?)
                    } else {
                        i128::MAX
                    };
                    let mut buf = BoundedBuf::new();
                    for (i, c) in v.chars().enumerate() {
                        if (start..end).contains(&(i as i128 + 1)) {
                            buf.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes(), f)?
                        }
                    }
                    output(buf, f)
                }
                "translate" => {
                    let from = s(1, f)?;
                    let to = s(2, f)?;
                    let mut buf = BoundedBuf::new();
                    for c in v.chars() {
                        f.step(1 + from.len() + to.len())?;
                        let ch = if let Some(i) = from.chars().position(|x| x == c) {
                            to.chars().nth(i)
                        } else {
                            Some(c)
                        };
                        if let Some(x) = ch {
                            buf.extend_from_slice(x.encode_utf8(&mut [0; 4]).as_bytes(), f)?
                        }
                    }
                    output(buf, f)
                }
                "matches" | "tokenize" => {
                    let pattern = Pattern::compile(&s(1, f)?, false, f)?;
                    let flags = if args.len() == 3 {
                        s(2, f)?
                    } else {
                        Cow::Borrowed("")
                    };
                    if name == "matches" {
                        return boolean(pattern.find(v, 0, &flags, f)?.is_some(), f);
                    }
                    if pattern.find("", 0, &flags, f)?.is_some() {
                        return Err(BAD);
                    }
                    let mut out = Seq::new();
                    if !v.is_empty() {
                        let mut start = 0;
                        while let Some((i, j)) = pattern.find(v, start, &flags, f)? {
                            if i == j {
                                return Err(BAD);
                            }
                            out.push(Item::text(&v[start..i], f)?, f)?;
                            start = j;
                        }
                        out.push(Item::text(&v[start..], f)?, f)?;
                    }
                    Ok(out)
                }
                _ => Err(BAD),
            }
        }
    }
}
