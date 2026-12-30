use super::*;
use std::borrow::Cow;

fn word(s: &str) -> &str {
    let rest =
        s.trim_start_matches(|c: char| c.is_alphanumeric() || matches!(c, '$' | '_' | '.' | '\\'));
    &s[..s.len() - rest.len()]
}

fn quoted(s: &str, quote: char) -> Result<&str> {
    let mut end = 1;
    loop {
        end += s[end..].find(quote).ok_or_else(uncertain)? + 1;
        if !s[end..].starts_with(quote) {
            return Ok(&s[..end]);
        }
        end += 1;
    }
}

pub(super) fn for_engine<'a>(
    text: &'a str,
    columns: &[table::Column],
    pos: CellPos,
    f: &mut Fuel,
) -> Result<Cow<'a, str>> {
    if !text.contains("[[#This Row],[") && !text.contains(char::is_whitespace) {
        return Ok(text.into());
    }
    f.reserve(text.len().saturating_mul(3))?;
    f.step(text.len())?;
    let mut out = String::new();
    let normalized = text.replace("\r\n", "\n");
    let mut s = normalized.as_str();
    'tokens: while let Some(c) = s.chars().next() {
        if matches!(c, '"' | '\'') {
            let literal = quoted(s, c)?;
            out.push_str(literal);
            s = &s[literal.len()..];
            continue;
        }
        let token = word(s);
        if token.is_empty() {
            out.push(c);
            s = &s[c.len_utf8()..];
            continue;
        }
        if s[token.len()..].starts_with("[[#This Row],[") {
            for column in columns {
                f.step(column.token.len())?;
                if column.first <= pos.row && pos.row <= column.last && s.starts_with(&column.token)
                {
                    out.push_str(&CellPos::new(pos.row, column.column).to_string());
                    s = &s[column.token.len()..];
                    continue 'tokens;
                }
            }
        }
        out.push_str(token);
        s = &s[token.len()..];
        if s.trim_start().starts_with('(') && CellPos::parse(token).is_some() {
            s = s.trim_start();
        }
    }
    Ok(out.into())
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum Extent {
    Cell,
    Rows,
    Columns,
}

fn endpoint(token: &str) -> Option<(Extent, CellPos)> {
    if let Some(cell) = CellPos::parse(token) {
        return Some((Extent::Cell, cell));
    }
    let bare = token.strip_prefix('$').unwrap_or(token);
    if bare.is_empty() || bare.len() > 7 {
        return None;
    }
    if bare.bytes().all(|b| b.is_ascii_digit()) {
        CellPos::parse(&format!("A{bare}")).map(|p| (Extent::Rows, p))
    } else if bare.len() <= 3 && bare.bytes().all(|b| b.is_ascii_alphabetic()) {
        CellPos::parse(&format!("{bare}1")).map(|p| (Extent::Columns, p))
    } else {
        None
    }
}

fn write_address(out: &mut String, token: &str, extent: Extent, pos: CellPos) {
    let addr = pos.to_string();
    let cut = addr.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    if token.starts_with('$') {
        out.push('$');
    }
    if extent != Extent::Rows {
        out.push_str(&addr[..cut]);
    }
    if extent != Extent::Columns {
        if token[1..].contains('$') {
            out.push('$');
        }
        out.push_str(&addr[cut..]);
    }
}

impl Layout {
    fn range(
        &self,
        sheet: u32,
        projection: Projection,
        extent: Extent,
        a: CellPos,
        b: CellPos,
    ) -> Result<Option<(CellPos, CellPos)>> {
        let bounds = |axis, x, y| -> Result<Option<(u32, u32)>> {
            let reverse = x > y;
            let (lo, hi) = if reverse { (y, x) } else { (x, y) };
            let first = self.coordinate(sheet, axis, projection, lo, 1)?;
            let last = self.coordinate(sheet, axis, projection, hi, -1)?;
            Ok(first
                .zip(last)
                .filter(|(l, h)| l <= h)
                .map(|(l, h)| if reverse { (h, l) } else { (l, h) }))
        };
        let rows = if extent == Extent::Columns {
            Some((0, 0))
        } else {
            bounds(Axis::Row, a.row, b.row)?
        };
        let cols = if extent == Extent::Rows {
            Some((0, 0))
        } else {
            bounds(Axis::Column, a.col, b.col)?
        };
        Ok(rows
            .zip(cols)
            .map(|((r, s), (c, d))| (CellPos::new(r, c), CellPos::new(s, d))))
    }

    pub(super) fn rewrite(
        &self,
        node: &mut Block,
        sheet: u32,
        projection: Projection,
        f: &mut Fuel,
    ) -> Result<()> {
        if node.skin.deleted_target {
            return Ok(());
        }
        let rewritten = self
            .formula(&node.skin.text, sheet, projection, f)
            .and_then(|text| {
                let range = node
                    .get("ref")
                    .map(|s| self.formula(s, sheet, projection, f))
                    .transpose()?;
                Ok((text, range))
            });
        match rewritten {
            Err(Error::Conflict(DeletedTarget)) => node.skin.deleted_target = true,
            Err(error) => return Err(error),
            Ok((next, range)) => {
                if let Some(range) = range {
                    node.attr("ref", Some(&range), f)?;
                }
                node.set_text(&next, f)?;
            }
        }
        Ok(())
    }
    pub(super) fn formula(
        &self,
        expr: &str,
        sheet: u32,
        projection: Projection,
        f: &mut Fuel,
    ) -> Result<String> {
        f.step(
            expr.len()
                .saturating_mul(1 + self.shifts.len().checked_ilog2().unwrap_or(0) as usize),
        )?;
        f.reserve(expr.len().saturating_mul(2))?;
        if !self.changes_coordinates() {
            return Ok(expr.to_owned());
        }
        let mut out = String::new();
        let mut s = expr;
        let mut scope = sheet;
        while let Some(first) = s.chars().next() {
            let token = if matches!(first, '"' | '\'') {
                quoted(s, first)?
            } else {
                word(s)
            };
            if token.is_empty() {
                if first == '[' && !self.shifts.is_empty() {
                    return Err(uncertain());
                }
                out.push(first);
                s = &s[first.len_utf8()..];
                if !first.is_whitespace() {
                    scope = sheet;
                }
                continue;
            }
            s = &s[token.len()..];
            if first == '"' {
                out.push_str(token);
                continue;
            }
            if let Some(rest) = s.strip_prefix('!') {
                let name = if first == '\'' {
                    token[1..token.len() - 1].replace("''", "'")
                } else {
                    token.to_owned()
                };
                if let Some((id, new)) = self.names.get(&name.to_lowercase()) {
                    scope = *id;
                    let rename = match projection {
                        Projection::ToBranch(side) => self.renamed.contains(&(*id, side)),
                        _ => true,
                    };
                    if self.deleted.contains(id) && !matches!(projection, Projection::ToBranch(_)) {
                        return Err(Error::Conflict(DeletedTarget));
                    }
                    if !rename || new == &name {
                        out.push_str(token)
                    } else {
                        f.reserve(new.len().saturating_mul(4))?;
                        if first != '\''
                            && word(new) == new
                            && !new.starts_with(|c: char| c.is_ascii_digit())
                            && CellPos::parse(new).is_none()
                        {
                            out.push_str(new);
                        } else {
                            out.push('\'');
                            out.push_str(&new.replace('\'', "''"));
                            out.push('\'');
                        }
                    }
                } else {
                    scope = 0;
                    out.push_str(token)
                }
                out.push('!');
                s = rest;
                continue;
            }
            if s.trim_start().starts_with('(') {
                out.push_str(token);
                continue;
            }
            if let Some(rest) = s.trim_start().strip_prefix(':').map(str::trim_start) {
                let end = word(rest);
                if let (Some((kind, a)), Some((other, b))) = (endpoint(token), endpoint(end))
                    && kind == other
                    && !rest[end.len()..].starts_with('!')
                {
                    let (x, y) = self
                        .range(scope, projection, kind, a, b)?
                        .ok_or(Error::Conflict(DeletedTarget))?;
                    if x == a {
                        out.push_str(token)
                    } else {
                        write_address(&mut out, token, kind, x);
                    }
                    out.push_str(&s[..s.len() - rest.len()]);
                    if y == b {
                        out.push_str(end)
                    } else {
                        write_address(&mut out, end, kind, y);
                    }
                    s = &rest[end.len()..];
                    scope = sheet;
                    continue;
                }
            }
            if let Some(pos) = CellPos::parse(token) {
                match self.moved(scope, projection, pos)? {
                    Some(next) if next != pos => write_address(&mut out, token, Extent::Cell, next),
                    Some(_) => out.push_str(token),
                    None => return Err(Error::Conflict(DeletedTarget)),
                }
            } else {
                out.push_str(token);
            }
            scope = sheet;
        }
        Ok(out)
    }
}
