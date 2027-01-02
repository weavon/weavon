use super::*;
pub(super) struct Change {
    pub input: Vec<u16>,
    pub output: Vec<u16>,
}

impl Change {
    pub fn infer(
        &self,
        t: Data<'_>,
        known: &Map<u16, Vec<char>>,
        proposed: &mut Map<u16, Vec<char>>,
    ) -> Result<()> {
        let [out] = self.output.as_slice() else {
            return Ok(());
        };
        if known.contains_key(out) {
            return Ok(());
        }
        let mut seq = Vec::new();
        for g in &self.input {
            let Some(chars) = known.get(g) else {
                return Ok(());
            };
            if seq.len() + chars.len() > 4096 {
                return Err(Error::Limit);
            }
            t.work(chars.len(), 8)?;
            seq.extend_from_slice(chars);
        }
        if proposed.get(out).is_none_or(|old| seq < *old) {
            proposed.insert(*out, seq);
        }
        Ok(())
    }
}
pub(super) fn visit(
    ty: u16,
    t: Data<'_>,
    map: &Gids,
    targets: Option<&Set<u16>>,
    mut changes: Option<&mut Vec<Change>>,
) -> Result<Option<Vec<u8>>> {
    let fmt = t.u(0)?;
    if fmt != 1 && !(ty == 1 && fmt == 2) {
        return Err(Error::Invalid);
    }
    let emit = changes.is_none();
    let mut ids = Vec::new();
    let mut subs = Vec::new();
    let mut parts = Vec::new();
    let mut b = words(&[if ty == 1 { 2 } else { 1 }, 0]);
    let mut nested = Vec::new();
    let mut count = 4;
    if ty == 8 {
        for _ in 0..2 {
            let n = t.n(count)?;
            count += 2;
            push(&mut b, small(n)?);
            for _ in 0..n {
                let set = mapped(t.sub(count)?, map)?;
                count += 2;
                if set.is_empty() {
                    return Ok(None);
                }
                nested.push((b.len(), cov(&set)?));
                push(&mut b, 0)
            }
        }
    }
    for (index, g) in coverage(t.sub(2)?, map)? {
        if targets.is_some_and(|s| !s.contains(&g)) {
            continue;
        }
        t.work(1, 96)?;
        match ty {
            1 | 8 => {
                let out = if ty == 1 && fmt == 1 {
                    g.wrapping_add(t.u(4)?)
                } else {
                    if index >= t.n(count)? {
                        return Err(Error::Invalid);
                    }
                    t.u(count + 2 + 2 * index)?
                };
                if let Some(list) = &mut changes {
                    list.push(Change {
                        input: vec![g],
                        output: vec![out],
                    });
                } else {
                    subs.push(translated(map, out)?)
                }
            }
            2 | 3 => {
                let seq = counted(item(t, 4, index)?, 0)?;
                if let Some(list) = &mut changes {
                    if ty == 2 {
                        list.push(Change {
                            input: vec![g],
                            output: seq,
                        });
                    } else {
                        t.work(seq.len(), 144)?;
                        for out in seq {
                            list.push(Change {
                                input: vec![g],
                                output: vec![out],
                            })
                        }
                    }
                } else {
                    let mut body = words(&[small(seq.len())?]);
                    for out in seq {
                        push(&mut body, translated(map, out)?)
                    }
                    parts.push(body);
                }
            }
            4 => {
                let set = item(t, 4, index)?;
                let mut ligs = Vec::new();
                for j in 0..set.n(0)? {
                    let lig = item(set, 0, j)?;
                    let n = lig.n(2)?;
                    if n < 2 {
                        return Err(Error::Invalid);
                    }
                    let mut source = vec![g];
                    source.extend(lig.words(4, n - 1)?);
                    if source.iter().any(|k| !map.contains_key(k)) {
                        continue;
                    }
                    let out = lig.u(0)?;
                    if let Some(list) = &mut changes {
                        t.work(1, 144)?;
                        list.push(Change {
                            input: source,
                            output: vec![out],
                        });
                    } else {
                        let mut v = words(&[translated(map, out)?, small(n)?]);
                        for &k in &source[1..] {
                            push(&mut v, translated(map, k)?)
                        }
                        ligs.push(v)
                    }
                }
                if emit {
                    if ligs.is_empty() {
                        continue;
                    }
                    parts.push(array(vec![], &ligs)?)
                }
            }
            _ => return Err(Error::Unsupported(*b"GSUB")),
        }
        if emit {
            ids.push(translated(map, g)?)
        }
    }
    if ids.is_empty() {
        return Ok(None);
    }
    if ty == 1 || ty == 8 {
        push(&mut b, small(subs.len())?);
        b.extend(words(&subs))
    } else {
        b = array(b, &parts)?
    }
    link(&mut b, 2, &cov(&ids)?)?;
    for (p, v) in nested {
        link(&mut b, p, &v)?
    }
    Ok(Some(b))
}
