use super::inputs::{
    Cursor, decode_yaml_scalar, delimiter, fields, is_pandoc_defaults_key, scalar_plain,
};
use super::shell::{self, PandocVar, Word, has_pandoc_word, scan_shell_with_vars};
use super::*;

fn strip_comment(s: &str) -> &str {
    s[..delimiter(s, b'#').unwrap_or(s.len())].trim()
}

fn col_of(line: &str, slice: &str) -> usize {
    line[..slice.as_ptr() as usize - line.as_ptr() as usize]
        .chars()
        .count()
        + 1
}

fn is_block_header(val: &str) -> Option<bool> {
    let first = val.as_bytes().first().copied()?;
    (first == b'|' || first == b'>')
        .then(|| {
            val[1..]
                .split('#')
                .next()
                .unwrap_or("")
                .trim()
                .bytes()
                .all(|b| matches!(b, b'-' | b'+' | b'1'..=b'9'))
                .then_some(first == b'>')
        })
        .flatten()
}

fn scan_yaml_scalar_cmd(
    code: &str,
    line_no: usize,
    col: usize,
    vars: &mut BoundedVec<PandocVar>,
    ctx: Context<'_>,
    report: &mut Report<'_>,
    fuel: &mut Fuel,
) -> Result<()> {
    if code.starts_with(['\'', '"']) {
        if let Some(decoded) = decode_yaml_scalar(code, fuel)? {
            scan_shell_with_vars(&decoded, line_no, col, vars, ctx, report, fuel)?;
        } else {
            report.complete = false;
        }
    } else {
        scan_shell_with_vars(code, line_no, col, vars, ctx, report, fuel)?;
    }
    Ok(())
}

#[inline(never)]
fn scan_yaml_argv(
    inner: &str,
    prefix: Option<&str>,
    line_no: usize,
    cursor: &mut Cursor<'_>,
    ctx: Context<'_>,
    report: &mut Report<'_>,
    fuel: &mut Fuel,
) -> Result<()> {
    let mut words = BoundedVec::new();
    if let Some(cmd) = prefix {
        words.push(
            Word {
                text: join(&[cmd], fuel)?,
                at: (line_no, cursor.column),
                dynamic: false,
            },
            fuel,
        )?;
    }
    for entry in fields(inner).map(str::trim).filter(|s| !s.is_empty()) {
        let Some(decoded) = decode_yaml_scalar(entry, fuel)? else {
            report.complete = false;
            return Ok(());
        };
        let (_, col) = cursor.advance(entry)?;
        let dynamic = decoded.contains(['$', '\x60']);
        words.push(
            Word {
                text: join(&[&decoded], fuel)?,
                at: (line_no, col),
                dynamic,
            },
            fuel,
        )?;
    }
    shell::command(&words, false, ctx, report, fuel)
}

fn is_mapping_key_line(code: &str) -> bool {
    delimiter(code, b':').is_some_and(|i| {
        code.as_bytes()
            .get(i + 1)
            .is_none_or(u8::is_ascii_whitespace)
    })
}

fn has_defaults_marker(text: &str, base_indent: usize) -> bool {
    text.lines().any(|l| {
        let trimmed = l.trim_start();
        if l.len() - trimmed.len() != base_indent || trimmed.starts_with('#') {
            return false;
        }
        let code = strip_comment(trimmed);
        delimiter(code, b':').is_some_and(|i| {
            let k = key_alias(scalar_plain(&code[..i]));
            let v = code[i + 1..].trim();
            matches!(
                k,
                "from"
                    | "to"
                    | "input-file"
                    | "output-file"
                    | "pdf-engine"
                    | "latex-engine"
                    | "defaults"
            ) && !v.is_empty()
                || k == "input-files"
        })
    })
}

struct ScriptState<'c> {
    ctx: Context<'c>,
    block: Option<(usize, usize, bool, BoundedBuf)>,
    flow_cmd: Option<(usize, usize, bool, BoundedBuf)>,
    vars: BoundedVec<PandocVar>,
    vars_indent: Option<usize>,
}

impl<'c> ScriptState<'c> {
    fn clear_vars(&mut self) {
        while self.vars.pop().is_some() {}
        self.vars_indent = None;
    }

    fn flush_block(&mut self, report: &mut Report<'_>, fuel: &mut Fuel) -> Result<()> {
        if let Some((_, start_line, _, buf)) = self.block.take() {
            scan_shell_with_vars(
                &into_utf8(buf)?,
                start_line,
                1,
                &mut self.vars,
                self.ctx,
                report,
                fuel,
            )?;
        }
        Ok(())
    }

    #[inline(never)]
    fn scan_inline(
        &mut self,
        line: &str,
        val: &str,
        line_no: usize,
        argv: bool,
        report: &mut Report<'_>,
        fuel: &mut Fuel,
    ) -> Result<()> {
        let code = strip_comment(val);
        if code.is_empty() {
            return Ok(());
        }
        let mut cursor = Cursor {
            remaining: val,
            line: line_no,
            column: col_of(line, val),
        };
        if let Some(inner) = code.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            if !argv {
                for entry in fields(inner).map(str::trim).filter(|s| !s.is_empty()) {
                    let (_, col) = cursor.advance(entry)?;
                    if let Some(nested) = entry.strip_prefix('[').and_then(|s| s.strip_suffix(']'))
                    {
                        let mut nested_cursor = Cursor {
                            remaining: entry,
                            line: line_no,
                            column: col,
                        };
                        scan_yaml_argv(
                            nested,
                            None,
                            line_no,
                            &mut nested_cursor,
                            self.ctx,
                            report,
                            fuel,
                        )?;
                    } else {
                        scan_yaml_scalar_cmd(
                            entry,
                            line_no,
                            col,
                            &mut self.vars,
                            self.ctx,
                            report,
                            fuel,
                        )?;
                    }
                }
                return Ok(());
            }
            return scan_yaml_argv(inner, None, line_no, &mut cursor, self.ctx, report, fuel);
        }
        let (_, col) = cursor.advance(code)?;
        if code.starts_with(['\'', '"']) {
            scan_yaml_scalar_cmd(code, line_no, col, &mut self.vars, self.ctx, report, fuel)
        } else {
            scan_shell_with_vars(val, line_no, col, &mut self.vars, self.ctx, report, fuel)
        }
    }

    fn dispatch_value(
        &mut self,
        line: &str,
        val: &str,
        pos: (usize, usize, usize),
        argv: bool,
        report: &mut Report<'_>,
        fuel: &mut Fuel,
    ) -> Result<()> {
        let (indent, key_indent, line_no) = pos;
        let code = strip_comment(val);
        if let Some(folded) = is_block_header(val) {
            self.block = Some((indent, line_no + 1, folded, BoundedBuf::new()));
        } else if code.starts_with('[') && !code.ends_with(']') {
            let mut buf = BoundedBuf::new();
            push_bytes(&mut buf, code.as_bytes(), fuel)?;
            self.flow_cmd = Some((line_no, key_indent, argv, buf));
        } else {
            self.scan_inline(line, val, line_no, argv, report, fuel)?;
        }
        Ok(())
    }
}

#[inline(never)]
pub(super) fn scan_yaml_scripts(
    text: &str,
    ctx: Context<'_>,
    report: &mut Report<'_>,
    fuel: &mut Fuel,
) -> Result<()> {
    let base_indent = text
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
        .map(|l| l.len() - l.trim_start().len())
        .min()
        .unwrap_or(0);
    let is_defaults = has_defaults_marker(text, base_indent);
    let mut top_pandoc: Option<&str> = None;
    let mut top_metadata = false;
    let mut list_indent: Option<usize> = None;
    let mut k8s_pandoc_indent: Option<usize> = None;
    let mut state = ScriptState {
        ctx,
        block: None,
        flow_cmd: None,
        vars: BoundedVec::new(),
        vars_indent: None,
    };
    for (idx, line) in text.lines().enumerate() {
        let line_no = idx + 1;
        let trimmed_start = line.trim_start();
        let indent = line.len() - trimmed_start.len();
        if let Some((start_line, key_indent, argv, ref mut buf)) = state.flow_cmd {
            let code = strip_comment(trimmed_start);
            if !code.is_empty() {
                push_bytes(buf, b" ", fuel)?;
                push_bytes(buf, code.as_bytes(), fuel)?;
                if code.ends_with(']') {
                    let joined = into_utf8(core::mem::take(buf))?;
                    state.flow_cmd = None;
                    if argv && has_pandoc_word(&joined) {
                        k8s_pandoc_indent = Some(key_indent);
                    }
                    state.scan_inline(&joined, &joined, start_line, argv, report, fuel)?;
                }
            }
            continue;
        }
        if let Some((block_indent, _, folded, ref mut buf)) = state.block {
            if trimmed_start.is_empty() || indent > block_indent {
                push_bytes(buf, line.as_bytes(), fuel)?;
                push_bytes(buf, if folded { b" " } else { b"\n" }, fuel)?;
                continue;
            }
            state.flush_block(report, fuel)?;
        }
        if trimmed_start.is_empty() || trimmed_start.starts_with('#') {
            continue;
        }
        if let Some(vi) = state.vars_indent
            && (indent < vi
                || (list_indent.is_none() && indent == vi && trimmed_start.starts_with("- ")))
        {
            state.clear_vars();
        }
        if let Some(ki) = k8s_pandoc_indent
            && (indent < ki || (indent == ki && trimmed_start.starts_with("- ")))
        {
            k8s_pandoc_indent = None;
        }
        if indent == base_indent && !trimmed_start.starts_with("- ") {
            let raw = strip_comment(trimmed_start);
            if let Some(i) = delimiter(raw, b':') {
                let k = key_alias(scalar_plain(&raw[..i]));
                let v = raw[i + 1..].trim();
                top_metadata = k == "metadata" || (is_defaults && k == "variables");
                let pandoc_key = is_pandoc_defaults_key(k)
                    && (k != "variables" || is_defaults)
                    && (k != "defaults" || !v.is_empty());
                top_pandoc = pandoc_key.then_some(k);
            } else {
                top_pandoc = None;
                top_metadata = false;
            }
        }
        if top_metadata {
            continue;
        }
        let body = trimmed_start
            .strip_prefix("- ")
            .map_or(trimmed_start, str::trim_start);
        let key_indent = line.len() - body.len();
        if let Some(ki) = k8s_pandoc_indent
            && key_indent == ki
            && let Some(after_colon) = delimiter(body, b':')
                .and_then(|i| (scalar_plain(&body[..i]) == "args").then_some(&body[i + 1..]))
        {
            let val = after_colon.trim();
            let code = strip_comment(val);
            if let Some(inner) = code.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
                let mut cursor = Cursor {
                    remaining: val,
                    line: line_no,
                    column: col_of(line, val),
                };
                scan_yaml_argv(
                    inner,
                    Some("pandoc"),
                    line_no,
                    &mut cursor,
                    ctx,
                    report,
                    fuel,
                )?;
            } else {
                report.complete = false;
            }
            continue;
        }
        if let Some((key, after_colon)) = delimiter(body, b':').and_then(|i| {
            let key = scalar_plain(&body[..i]);
            in_pool_list(rules::LIST_YAML_SCRIPTS, key).then_some((key, &body[i + 1..]))
        }) {
            list_indent = None;
            if state.vars_indent != Some(indent) || trimmed_start.starts_with("- ") {
                state.clear_vars();
                state.vars_indent = Some(indent);
            }
            let val = after_colon.trim();
            if key == "command" && has_pandoc_word(strip_comment(val)) {
                k8s_pandoc_indent = Some(key_indent);
            }
            if val.is_empty() {
                if key != "run" && key != "command" {
                    list_indent = Some(indent);
                }
            } else {
                state.dispatch_value(
                    line,
                    val,
                    (indent, key_indent, line_no),
                    key == "command",
                    report,
                    fuel,
                )?;
            }
            continue;
        }
        if let Some(li) = list_indent {
            if indent >= li
                && let Some(item) = trimmed_start.strip_prefix("- ")
            {
                state.dispatch_value(
                    line,
                    item.trim(),
                    (indent, key_indent, line_no),
                    true,
                    report,
                    fuel,
                )?;
                continue;
            }
            if indent <= li {
                list_indent = None;
            }
        }
        let code = strip_comment(line);
        let nested_unknown_key = indent > base_indent
            && !trimmed_start.starts_with("- ")
            && is_mapping_key_line(code)
            && !matches!(
                top_pandoc,
                Some("metadata" | "variables" | "math-method" | "html-math-method")
            )
            && !(top_pandoc == Some("filter")
                && (trimmed_start.starts_with("type:") || trimmed_start.starts_with("path:")));
        if (top_pandoc.is_none() || nested_unknown_key) && !is_defaults && has_pandoc_word(code) {
            report.complete = false;
        }
    }
    if state.flow_cmd.is_some() {
        report.complete = false;
    }
    state.flush_block(report, fuel)
}
