use super::{BookInput, Edit, Error, History, Result, proof::Encoding};
use alloc::{string::String, sync::Arc, vec::Vec};
use core::{
    fmt::{self, Write},
    str::FromStr,
};
use weavon_base::{
    BoundedBuf, BoundedVec, Fuel,
    json::{JsonKind, JsonRef, JsonValue},
};
use weavon_flow::{
    ChapterInput, CrossRefSpec, FloatQueueCounts, FlowBlock, IncrementalBook, PageModelConfig, Sp,
};

struct Encoder<'a> {
    bytes: BoundedBuf,
    fuel: &'a mut Fuel,
    error: Option<weavon_base::BudgetError>,
}

impl Write for Encoder<'_> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.fuel
            .step(s.len())
            .and_then(|()| self.bytes.extend_from_slice(s.as_bytes(), self.fuel))
            .map_err(|e| {
                self.error = Some(e);
                fmt::Error
            })
    }
}

impl Encoder<'_> {
    fn string(&mut self, s: &str) -> fmt::Result {
        self.write_char('"')?;
        for c in s.chars() {
            match c {
                '"' | '\\' => write!(self, "\\{c}")?,
                '\n' => self.write_str("\\n")?,
                '\t' => self.write_str("\\t")?,
                '\r' => self.write_str("\\r")?,
                '\u{8}' => self.write_str("\\b")?,
                '\u{c}' => self.write_str("\\f")?,
                '\0'..='\u{1f}' => write!(self, "\\u{:04x}", c as u32)?,
                _ => self.write_char(c)?,
            }
        }
        self.write_char('"')
    }

    fn list<T>(
        &mut self,
        values: &[T],
        mut item: impl FnMut(&mut Self, &T) -> fmt::Result,
    ) -> fmt::Result {
        self.write_char('[')?;
        for (i, v) in values.iter().enumerate() {
            if i != 0 {
                self.write_char(',')?;
            }
            item(self, v)?;
        }
        self.write_char(']')
    }

    fn widths(&mut self, a: &[u32; 6]) -> fmt::Result {
        self.list(a, |out, n| write!(out, "{n}"))
    }

    fn style(&mut self, s: &PageModelConfig) -> fmt::Result {
        write!(
            self,
            "[{},{},{},{},",
            s.page_width_sp.0, s.line_height_sp.0, s.recto_capacity_lines, s.verso_capacity_lines
        )?;
        self.widths(&s.page_number_extra_slots_by_digits)?;
        write!(
            self,
            ",{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}]",
            s.base_page_cost,
            s.recto_page_cost,
            s.verso_page_cost,
            s.slack_quadratic_weight,
            s.recto_slack_linear_weight,
            s.verso_slack_linear_weight,
            s.max_note_lines_per_page,
            s.split_note_penalty,
            s.deferred_note_penalty,
            s.single_line_note_penalty,
            s.float_lines_per_item,
            s.max_floats_per_page,
            s.max_margin_floats_per_page,
            s.float_defer_penalty,
            s.allow_float_only_pages,
            s.verso_slack_balance_weight,
            s.charge_last_page_slack,
            s.require_final_flush
        )
    }

    fn block(&mut self, b: &FlowBlock) -> fmt::Result {
        if *b == FlowBlock::plain(b.id, b.base_lines) {
            return write!(self, "[{},{}]", b.id, b.base_lines);
        }
        let q = b.floats;
        write!(
            self,
            "[{},{},{},{},{},{},{},",
            b.id, b.base_lines, b.note_lines, q.top, q.bottom, q.page, q.margin
        )?;
        if let Some(t) = b.target_id {
            write!(self, "{t}")?;
        } else {
            self.write_str("null")?;
        }
        write!(
            self,
            ",{},{},",
            b.continuation_lines_on_next, b.break_after_penalty
        )?;
        self.list(&b.cross_refs, |o, r| {
            write!(o, "[{},", r.target_id)?;
            o.widths(&r.extra_lines_by_digits)?;
            o.write_char(']')
        })?;
        self.write_char(']')
    }

    fn stack(&mut self, stack: &[Arc<[Edit]>]) -> fmt::Result {
        self.list(stack, |out, batch| {
            out.list(batch, |o, e| {
                match e {
                    Edit::Block(c, b, x) => {
                        write!(o, "[0,{c},{b},")?;
                        o.block(x)?;
                    }
                    Edit::Style(s) => {
                        o.write_str("[1,")?;
                        o.style(s)?;
                    }
                    Edit::Move(a, b) => write!(o, "[2,{a},{b}")?,
                    Edit::Section(r, to) => write!(o, "[3,{},{},{to}", r.start, r.end)?,
                }
                o.write_char(']')
            })
        })
    }
}

fn encode(f: &mut Fuel, emit: impl FnOnce(&mut Encoder<'_>) -> fmt::Result) -> Result<Vec<u8>> {
    let mut out = Encoder {
        bytes: BoundedBuf::new(),
        fuel: f,
        error: None,
    };
    emit(&mut out).map_err(|_| out.error.map_or(Error::Invalid, Error::Budget))?;
    Ok(out.bytes.into_vec())
}

pub(crate) fn source(
    book: &IncrementalBook,
    radius: u64,
    encoding: Encoding,
    pending_move: Option<(usize, usize)>,
    f: &mut Fuel,
) -> Result<Vec<u8>> {
    let mut names = BoundedVec::new();
    for island in book.island_snapshots() {
        names.push(island, f)?;
    }
    if let Some((from, to)) = pending_move {
        if from < to {
            names[from..=to].rotate_left(1);
        } else {
            names[to..=from].rotate_right(1);
        }
    }
    encode(f, |o| {
        o.write_str("{\"chapters\":[")?;
        for (i, name) in names.iter().enumerate() {
            if i > 0 {
                o.write_char(',')?;
            }
            o.write_char('[')?;
            o.string(&name.island_id)?;
            o.write_char(',')?;
            o.string(&name.chapter_ref)?;
            o.write_char(',')?;
            let mut next_id = None;
            o.list(book.chapter_blocks(i).ok_or(fmt::Error)?, |out, b| {
                let sequential = next_id == Some(b.id);
                next_id = b.id.checked_add(1);
                if encoding == Encoding::V1
                    || !sequential
                    || b.target_id.is_some()
                    || !b.cross_refs.is_empty()
                    || b.continuation_lines_on_next != 0
                    || b.break_after_penalty != 0
                {
                    return out.block(b);
                }
                let q = b.floats;
                if b.note_lines == 0 && q.is_empty() {
                    write!(out, "{}", b.base_lines)
                } else {
                    write!(
                        out,
                        "[{},{},{},{},{},{}]",
                        b.base_lines, b.note_lines, q.top, q.bottom, q.page, q.margin
                    )
                }
            })?;
            o.write_char(']')?;
        }
        write!(o, "],\"radius\":{radius},\"style\":")?;
        o.style(book.config())?;
        o.write_char('}')
    })
}

impl History {
    pub(crate) fn bytes(&self, f: &mut Fuel) -> Result<Vec<u8>> {
        encode(f, |o| {
            o.write_str("{\"redo\":")?;
            o.stack(&self.redo)?;
            write!(o, ",\"ticket\":{},\"undo\":", self.ticket)?;
            o.stack(&self.undo)?;
            o.write_char('}')
        })
    }
}

fn at(v: JsonRef<'_>, i: usize) -> Result<JsonRef<'_>> {
    v.element(i).ok_or(Error::Invalid)
}
fn number<T: FromStr>(v: JsonRef<'_>) -> Result<T> {
    if let JsonKind::Number(n) = v.kind() {
        n.parse().map_err(|_| Error::Invalid)
    } else {
        Err(Error::Invalid)
    }
}
fn n<T: FromStr>(v: JsonRef<'_>, i: usize) -> Result<T> {
    number(at(v, i)?)
}
fn boolean(v: JsonRef<'_>, i: usize) -> Result<bool> {
    if let JsonKind::Bool(b) = at(v, i)?.kind() {
        Ok(b)
    } else {
        Err(Error::Invalid)
    }
}
fn text(v: JsonRef<'_>, i: usize, f: &mut Fuel) -> Result<String> {
    if let JsonKind::String(s) = at(v, i)?.kind() {
        f.reserve(s.len())?;
        Ok(s.into())
    } else {
        Err(Error::Invalid)
    }
}
fn list<T>(
    v: JsonRef<'_>,
    f: &mut Fuel,
    mut parse: impl FnMut(JsonRef<'_>, &mut Fuel) -> Result<T>,
) -> Result<Vec<T>> {
    let JsonKind::Array(len) = v.kind() else {
        return Err(Error::Invalid);
    };
    let mut out = BoundedVec::new();
    out.try_reserve_exact(len, f)?;
    for i in 0..len {
        out.push(parse(at(v, i)?, f)?, f)?;
    }
    Ok(out.into_vec())
}
fn widths(v: JsonRef<'_>) -> Result<[u32; 6]> {
    Ok([n(v, 0)?, n(v, 1)?, n(v, 2)?, n(v, 3)?, n(v, 4)?, n(v, 5)?])
}
fn style(v: JsonRef<'_>) -> Result<PageModelConfig> {
    Ok(PageModelConfig {
        page_width_sp: Sp(n(v, 0)?),
        line_height_sp: Sp(n(v, 1)?),
        recto_capacity_lines: n(v, 2)?,
        verso_capacity_lines: n(v, 3)?,
        page_number_extra_slots_by_digits: widths(at(v, 4)?)?,
        base_page_cost: n(v, 5)?,
        recto_page_cost: n(v, 6)?,
        verso_page_cost: n(v, 7)?,
        slack_quadratic_weight: n(v, 8)?,
        recto_slack_linear_weight: n(v, 9)?,
        verso_slack_linear_weight: n(v, 10)?,
        max_note_lines_per_page: n(v, 11)?,
        split_note_penalty: n(v, 12)?,
        deferred_note_penalty: n(v, 13)?,
        single_line_note_penalty: n(v, 14)?,
        float_lines_per_item: n(v, 15)?,
        max_floats_per_page: n(v, 16)?,
        max_margin_floats_per_page: n(v, 17)?,
        float_defer_penalty: n(v, 18)?,
        allow_float_only_pages: boolean(v, 19)?,
        verso_slack_balance_weight: n(v, 20)?,
        charge_last_page_slack: boolean(v, 21)?,
        require_final_flush: boolean(v, 22)?,
    })
}
fn block(v: JsonRef<'_>, f: &mut Fuel) -> Result<FlowBlock> {
    if v.kind() == JsonKind::Array(2) {
        return Ok(FlowBlock::plain(n(v, 0)?, n(v, 1)?));
    }
    Ok(FlowBlock {
        id: n(v, 0)?,
        base_lines: n(v, 1)?,
        note_lines: n(v, 2)?,
        floats: FloatQueueCounts {
            top: n(v, 3)?,
            bottom: n(v, 4)?,
            page: n(v, 5)?,
            margin: n(v, 6)?,
        },
        target_id: match at(v, 7)?.kind() {
            JsonKind::Null => None,
            _ => Some(n(v, 7)?),
        },
        continuation_lines_on_next: n(v, 8)?,
        break_after_penalty: n(v, 9)?,
        cross_refs: list(at(v, 10)?, f, |r, _| {
            Ok(CrossRefSpec {
                target_id: n(r, 0)?,
                extra_lines_by_digits: widths(at(r, 1)?)?,
            })
        })?,
    })
}
fn stack(v: JsonRef<'_>, f: &mut Fuel) -> Result<Vec<Arc<[Edit]>>> {
    list(v, f, |batch, f| {
        let edits = list(batch, f, |e, f| match n::<u8>(e, 0)? {
            0 => Ok(Edit::Block(n(e, 1)?, n(e, 2)?, block(at(e, 3)?, f)?)),
            1 => Ok(Edit::Style(style(at(e, 1)?)?)),
            2 => Ok(Edit::Move(n(e, 1)?, n(e, 2)?)),
            3 => Ok(Edit::Section(n(e, 1)?..n(e, 2)?, n(e, 3)?)),
            _ => Err(Error::Invalid),
        })?;
        if edits.is_empty() {
            return Err(Error::Invalid);
        }
        f.reserve(size_of_val(edits.as_slice()) + 2 * size_of::<usize>())?;
        Ok(edits.into())
    })
}
pub(crate) fn input(bytes: &[u8], f: &mut Fuel) -> Result<BookInput> {
    let input = JsonValue::parse_bytes(bytes, f).map_err(store_error)?;
    let s = input.root();
    let chapters = list(s.get("chapters").ok_or(Error::Invalid)?, f, |c, f| {
        let mut next_id = None;
        Ok(ChapterInput {
            island_id: text(c, 0, f)?,
            chapter_ref: text(c, 1, f)?,
            blocks: list(at(c, 2)?, f, |v, f| {
                let b = match v.kind() {
                    JsonKind::Number(_) => {
                        FlowBlock::plain(next_id.ok_or(Error::Invalid)?, number(v)?)
                    }
                    JsonKind::Array(6) => FlowBlock {
                        note_lines: n(v, 1)?,
                        floats: FloatQueueCounts {
                            top: n(v, 2)?,
                            bottom: n(v, 3)?,
                            page: n(v, 4)?,
                            margin: n(v, 5)?,
                        },
                        ..FlowBlock::plain(next_id.ok_or(Error::Invalid)?, n(v, 0)?)
                    },
                    _ => block(v, f)?,
                };
                next_id = b.id.checked_add(1);
                Ok(b)
            })?,
        })
    })?;
    Ok(BookInput {
        chapters,
        style: style(s.get("style").ok_or(Error::Invalid)?)?,
        window_radius: number(s.get("radius").ok_or(Error::Invalid)?)?,
    })
}

pub(crate) fn history(bytes: &[u8], f: &mut Fuel) -> Result<History> {
    let saved = JsonValue::parse_bytes(bytes, f).map_err(store_error)?;
    let h = saved.root();
    Ok(History {
        undo: stack(h.get("undo").ok_or(Error::Invalid)?, f)?,
        redo: stack(h.get("redo").ok_or(Error::Invalid)?, f)?,
        ticket: number(h.get("ticket").ok_or(Error::Invalid)?)?,
    })
}

fn store_error(e: weavon_base::json::JsonError) -> Error {
    weavon_change_set::Error::from(e).into()
}
