use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use crate::CrateResult as Result;
use weavon_core::{Context, Error, LogMessage, SourcePos};

use crate::escape::{Line, args, name, scan, strip_number_registers};

const MAX_BYTES: usize = 64 << 20;
const MAX_OPERATIONS: usize = 1_000_000;

pub(super) fn expand<'a>(
    mut lines: Vec<Line<'a>>,
    size: usize,
    ctx: &mut Context,
) -> Result<Vec<Line<'a>>> {
    strip_number_registers(&mut lines, true, ctx);
    let input_limit = usize::try_from(ctx.limits.max_input_size).unwrap_or(usize::MAX);
    let expansion_limit = MAX_BYTES.min(input_limit);
    let mut expander = Expander {
        depth: ctx.limits.max_nesting_depth.min(64),
        ctx,
        macros: Vec::new(),
        strings: [("lq", "“"), ("rq", "”"), ("Tm", "™"), ("R", "®")]
            .into_iter()
            .map(|(name, text)| (name.into(), text.into()))
            .collect(),
        bytes: size
            .saturating_mul(64)
            .clamp(1024, MAX_BYTES)
            .min(expansion_limit),
        operations: size.saturating_mul(16).clamp(64, MAX_OPERATIONS),
        byte_limit: expansion_limit,
        operation_limit: MAX_OPERATIONS,
        include_bytes: input_limit.saturating_sub(size).min(MAX_BYTES),
        active_includes: Vec::new(),
        out: Vec::new(),
    };
    expander.replay(lines, None, 0, false)?;
    Ok(expander.out)
}

struct Expander<'c, 'a> {
    depth: usize,
    ctx: &'c mut Context,
    macros: Vec<(String, Vec<Line<'a>>)>,
    strings: Vec<(String, String)>,
    bytes: usize,
    operations: usize,
    // These limits cap total expansion even when includes add fuel.
    byte_limit: usize,
    operation_limit: usize,
    include_bytes: usize,
    active_includes: Vec<PathBuf>,
    out: Vec<Line<'a>>,
}

#[derive(Clone, Copy)]
struct CallArgs<'a> {
    name: &'a str,
    params: &'a [&'a str],
}

impl<'a> Expander<'_, 'a> {
    fn charge(&mut self, bytes: usize, line: &Line<'_>, level: usize) -> Result<()> {
        if level > self.depth || self.operations == 0 || bytes > self.bytes {
            return Err(crate::BoxError::from(
                line.error("The roff expansion exceeds the limit."),
            ));
        }
        self.operations -= 1;
        self.operation_limit -= 1;
        self.bytes -= bytes;
        self.byte_limit -= bytes;
        Ok(())
    }

    fn interpolate(&mut self, input: &str, line: &Line<'_>, level: usize) -> Result<String> {
        let mut out = String::with_capacity(input.len());
        let mut input = input;
        while let Some((plain, rest)) = input.split_once('\\') {
            out.push_str(plain);
            if let Some(rest) = rest.strip_prefix('*') {
                let (key, tail) = if let Some(rest) = rest.strip_prefix('[') {
                    let mut count = 1usize;
                    let mut end = rest.len();
                    for (i, ch) in rest.char_indices() {
                        if ch == '[' {
                            count += 1;
                        }
                        if ch == ']' {
                            count -= 1;
                            if count == 0 {
                                end = i;
                                break;
                            }
                        }
                    }
                    let (key, tail) = rest.split_at(end);
                    (
                        self.expansion_key(key, line, level)?,
                        tail.strip_prefix(']').unwrap_or(tail),
                    )
                } else if let Some(rest) = rest.strip_prefix("\\*") {
                    let (inner, tail) = name(rest);
                    let key = self.lookup_string(inner, line, level)?;
                    (key.trim_matches(['[', ']']).into(), tail)
                } else {
                    let (key, tail) = name(rest);
                    (key.to_owned(), tail)
                };
                out.push_str(&self.lookup_string(&key, line, level)?);
                input = tail;
            } else if let Some((key, tail)) = rest
                .strip_prefix("A'")
                .and_then(|value| value.split_once('\''))
            {
                out.push(
                    if self.get_macro(key).is_some() || self.get_string(key).is_some() {
                        '1'
                    } else {
                        '0'
                    },
                );
                input = tail;
            } else if let Some(ch) = rest.chars().next() {
                out.push('\\');
                out.push(ch);
                input = weavon_core::shared::str_from(rest, ch.len_utf8());
            } else {
                out.push('\\');
                return Ok(out);
            }
        }
        out.push_str(input);
        Ok(out)
    }

    fn expansion_key(&mut self, key: &str, line: &Line<'_>, level: usize) -> Result<String> {
        if key.contains("\\*") {
            self.charge(key.len(), line, level + 1)?;
            self.interpolate(key, line, level + 1)
        } else {
            Ok(key.into())
        }
    }

    fn get_macro(&self, key: &str) -> Option<&Vec<Line<'a>>> {
        self.macros.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    fn get_string(&self, key: &str) -> Option<&String> {
        self.strings.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    fn lookup_string(&mut self, key: &str, line: &Line<'_>, level: usize) -> Result<String> {
        self.charge(self.get_string(key).map_or(0, String::len), line, level + 1)?;
        if let Some(text) = self.get_string(key).cloned() {
            self.interpolate(&text, line, level + 1)
        } else {
            Ok(String::new())
        }
    }

    fn replay(
        &mut self,
        lines: Vec<Line<'a>>,
        call: Option<CallArgs<'_>>,
        level: usize,
        expanded: bool,
    ) -> Result<()> {
        let mut lines = lines.into_iter();
        let mut alternative = false;
        while let Some(mut line) = lines.next() {
            if expanded {
                self.charge(line.text.len(), &line, level)?;
            }
            if let Some(call) = call {
                let text = self.substitute(&line, call, level)?;
                line.expand(text);
            }
            let (mac, rest) = line.request(true);
            weavon_ast::match_name! { mac,
                "de" | "am" => {
                    let args = args(rest);
                    let Some(first) = args.first() else {
                        continue;
                    };
                    let key = first.text;
                    let end = weavon_data::concat2(".", args.get(1).map_or(".", |arg| arg.text));
                    let mut body = Vec::new();
                    for line in lines.by_ref() {
                        if line.text.trim_end() == end {
                            break;
                        }
                        body.push(line);
                    }
                    if let Some((_, old)) = self.macros.iter_mut().find(|(k, _)| k == key) {
                        if mac == "de" {
                            old.clear();
                        }
                        old.append(&mut body);
                    } else {
                        self.macros.push((key.into(), body));
                    }
                },
                "ds" | "as" => {
                    let (key, value) = rest.split_once([' ', '\t']).unwrap_or((rest, ""));
                    if key.is_empty() {
                        continue;
                    }
                    let value = value.trim_start();
                    let value = value.strip_prefix('"').unwrap_or(value);
                    if mac == "as" {
                        if let Some((_, slot)) = self.strings.iter_mut().find(|(k, _)| k == key) {
                            slot.push_str(value);
                        } else {
                            self.strings.push((key.into(), value.into()));
                        }
                    } else if let Some((_, slot)) = self.strings.iter_mut().find(|(k, _)| k == key)
                    {
                        *slot = value.into();
                    } else {
                        self.strings.push((key.into(), value.into()));
                    }
                },
                "if" | "ie" | "el" => {
                    let (accept, rest) = if mac == "el" {
                        (alternative, rest)
                    } else {
                        let (yes, body) = self.eval_condition(rest);
                        if mac == "ie" {
                            alternative = !yes;
                        }
                        (yes, body.trim_start())
                    };
                    if let Some(body) = rest.strip_prefix("\\{") {
                        let mut group = Vec::new();
                        let mut open = 1usize;
                        let mut current = Line {
                            text: body.trim_start().to_owned().into(),
                            ..line.clone()
                        };
                        loop {
                            let opens = current.text.matches("\\{").count();
                            let closes = current.text.matches("\\}").count();
                            open = open.saturating_add(opens).saturating_sub(closes);
                            if open == 0 {
                                if let Some((prefix, _)) = current.text.rsplit_once("\\}") {
                                    let prefix = prefix.trim_end();
                                    if !matches!(prefix, "" | ".") {
                                        current.text = prefix.to_owned().into();
                                        group.push(current);
                                    }
                                }
                                break;
                            }
                            if !current.text.is_empty() {
                                group.push(current);
                            }
                            let Some(next) = lines.next() else {
                                break;
                            };
                            current = next;
                        }
                        if accept {
                            self.charge(0, &line, level + 1)?;
                            self.replay(group, call, level + 1, true)?;
                        }
                    } else if accept && !rest.is_empty() {
                        self.charge(rest.len(), &line, level + 1)?;
                        self.replay(
                            vec![Line {
                                text: rest.to_owned().into(),
                                ..line
                            }],
                            call,
                            level + 1,
                            true,
                        )?;
                    }
                },
                "so" => self.include(&line, rest, level)?,
                _ => {
                    if let Some(body) = (!mac.is_empty())
                        .then(|| self.get_macro(mac))
                        .flatten()
                        .cloned()
                    {
                        let bytes = body.iter().fold(0usize, |bytes, line| {
                            bytes.saturating_add(line.text.len() + 1)
                        });
                        self.charge(bytes, &line, level + 1)?;
                        let params = args(rest).iter().map(|arg| arg.text).collect::<Vec<_>>();
                        let call = CallArgs {
                            name: mac,
                            params: &params,
                        };
                        self.replay(body, Some(call), level + 1, true)?;
                    } else {
                        if interpolates(&line.text) {
                            let text = self.interpolate(&line.text, &line, level)?;
                            line.expand(text);
                        }
                        self.out.push(line);
                    }
                },
            }
        }
        Ok(())
    }

    fn eval_condition<'b>(&self, rest: &'b str) -> (bool, &'b str) {
        let (negated, input) = rest
            .strip_prefix('!')
            .map_or((false, rest), |tail| (true, tail));
        if let Some(after_d) = input.strip_prefix('d') {
            let after_d = after_d.trim_start_matches([' ', '\t']);
            let (target, tail) = after_d.split_once([' ', '\t']).unwrap_or((after_d, ""));
            if !target.is_empty() {
                let defined = self.get_macro(target).is_some() || self.get_string(target).is_some();
                return (if negated { !defined } else { defined }, tail);
            }
            return (false, "");
        }
        let (token, tail) = input.split_once([' ', '\t']).unwrap_or((input, ""));
        let base = weavon_ast::match_name! { token,
            "n" | "1" | "\\n(.g" | "\\n[.g]" => true,
            "t" | "0" => false,
            _ => return (false, tail),
        };
        (if negated { !base } else { base }, tail)
    }

    fn substitute(&mut self, line: &Line<'_>, call: CallArgs<'_>, level: usize) -> Result<String> {
        let mut out = String::new();
        let mut input = &*line.text;
        while let Some((head, after_bs)) = input.split_once('\\') {
            out.push_str(head);
            let tail = after_bs
                .strip_prefix("\\$")
                .or_else(|| after_bs.strip_prefix('$'));
            let Some(tail) = tail else {
                out.push('\\');
                if let Some(ch) = after_bs.chars().next() {
                    out.push(ch);
                    input = weavon_core::shared::str_from(after_bs, ch.len_utf8());
                } else {
                    input = "";
                }
                continue;
            };
            if let Some(ch) = tail.chars().next() {
                match ch {
                    '0' => {
                        self.charge(call.name.len(), line, level)?;
                        out.push_str(call.name);
                    }
                    '*' => {
                        let joined = call.params.join(" ");
                        self.charge(joined.len(), line, level)?;
                        out.push_str(&joined);
                    }
                    '@' => {
                        let mut quoted = String::new();
                        for (i, param) in call.params.iter().enumerate() {
                            if i > 0 {
                                quoted.push(' ');
                            }
                            quoted.push('"');
                            quoted.push_str(param);
                            quoted.push('"');
                        }
                        self.charge(quoted.len(), line, level)?;
                        out.push_str(&quoted);
                    }
                    '1'..='9' => {
                        let value = ch
                            .to_digit(10)
                            .and_then(|index| index.checked_sub(1))
                            .and_then(|index| call.params.get(index as usize))
                            .copied()
                            .unwrap_or("");
                        self.charge(value.len(), line, level)?;
                        out.push_str(value);
                    }
                    _ => {}
                }
                input = weavon_core::shared::str_from(tail, ch.len_utf8());
            } else {
                input = tail;
            }
        }
        out.push_str(input);
        Ok(out)
    }

    fn include(&mut self, line: &Line<'_>, rest: &str, level: usize) -> Result<()> {
        let rest = self.interpolate(rest, line, level)?;
        let args = args(&rest);
        let Some(file) = args.first() else {
            return Ok(());
        };
        self.charge(0, line, level + 1)?;
        let pos = SourcePos::new(&*line.source, line.number.saturating_add(1), 1);
        let path = Path::new(file.text);
        let paths = if path.is_absolute() {
            vec![path.to_path_buf()]
        } else {
            self.ctx
                .state
                .resource_path
                .iter()
                .map(|dir| Path::new(dir).join(path))
                .collect()
        };
        let limit = usize::try_from(self.ctx.limits.max_resource_size).unwrap_or(usize::MAX);
        for path in paths {
            let name = path.to_string_lossy();
            if self.active_includes.contains(&path) {
                self.ctx.report(LogMessage::CircularReference(
                    weavon_core::shared::text_from(file.text),
                    line.pos(1),
                ));
                return Ok(());
            }
            let bytes = match self
                .ctx
                .host()
                .read_file_limited(&name, self.include_bytes.min(limit))
            {
                Ok(bytes) => bytes,
                Err(err) if err.kind() == ErrorKind::FileTooLarge => {
                    return Err(crate::BoxError::from(Error::Io(
                        weavon_ast::join_text!(name, ": ", err).into(),
                    )));
                }
                Err(_) => continue,
            };
            self.include_bytes = self
                .include_bytes
                .checked_sub(bytes.len())
                .ok_or_else(|| line.error("The roff include exceeds the size limit."))?;
            let Ok(text) = std::str::from_utf8(&bytes) else {
                self.ctx.report(LogMessage::CouldNotLoadIncludeFile(
                    weavon_core::shared::text_from(file.text),
                    pos,
                ));
                return Ok(());
            };
            self.bytes = self
                .bytes
                .saturating_add(bytes.len().saturating_mul(64))
                .min(self.byte_limit);
            self.operations = self
                .operations
                .saturating_add(bytes.len().saturating_mul(16))
                .min(self.operation_limit);
            let mut lines: Vec<Line<'static>> = scan(file.text, text)
                .into_iter()
                .map(Line::into_owned)
                .collect();
            strip_number_registers(&mut lines, true, self.ctx);
            self.active_includes.push(path);
            let result = self.replay(lines, None, level + 1, false);
            self.active_includes.pop();
            return result;
        }
        self.ctx.report(LogMessage::CouldNotLoadIncludeFile(
            weavon_core::shared::text_from(file.text),
            pos,
        ));
        Ok(())
    }
}

/// Reports if the text can hold an escape that [`Expander::interpolate`] replaces.
fn interpolates(text: &str) -> bool {
    text.split('\\')
        .skip(1)
        .any(|rest| rest.starts_with(['*', 'A']))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numeric_zero_takes_else_branch() {
        let input = ".ie 0 no\n.el yes\n";
        let lines = expand(scan("", input), input.len(), &mut Context::pure()).unwrap();
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].text, "yes");
    }
}
