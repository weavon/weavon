use crate::{Codec, Format, Limit, Result, Signature, Trials, Unsafe, opc, pdf};
use alloc::vec::Vec;
use core::fmt::{self, Write};
use weavon_base::{BoundedVec, Fuel, hash::Sha256, reserve_bounded};

pub(crate) struct Output<'a> {
    pub(crate) bytes: Vec<u8>,
    pub(crate) fuel: &'a mut Fuel,
}
impl<'a> Output<'a> {
    pub(crate) fn new(fuel: &'a mut Fuel) -> Self {
        Self {
            bytes: Vec::new(),
            fuel,
        }
    }
    pub(crate) fn reuse(bytes: &mut Vec<u8>, fuel: &'a mut Fuel) -> Self {
        bytes.clear();
        Self {
            bytes: core::mem::take(bytes),
            fuel,
        }
    }
    pub(crate) fn raw(&mut self, data: &[u8]) -> Result<()> {
        self.fuel.step(data.len())?;
        let space = self.bytes.capacity() - self.bytes.len();
        if data.len() > space {
            let growth = self.bytes.capacity().min(self.fuel.bytes_left());
            reserve_bounded(&mut self.bytes, data.len().max(space + growth), self.fuel)?;
        }
        self.bytes.extend_from_slice(data);
        Ok(())
    }
    pub(crate) fn finish(self) -> Vec<u8> {
        self.bytes
    }
}
impl Write for Output<'_> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.raw(s.as_bytes()).map_err(|_| fmt::Error)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Piece {
    Pair(&'static str, &'static str),
    Field(&'static str),
    YamlKey(u16),
    Command(&'static str),
    Environment(&'static str),
    OpenEnv(&'static str),
    CloseEnv(&'static str),
    CustomEnv(u16),
    OpenCustomEnv(u16),
    CloseCustomEnv(u16),
    Tag(&'static str, &'static str, &'static str),
    Object,
    Array,
    Row,
    Page(bool),
    Part(opc::Role, bool),
}
use Piece::*;

struct Node {
    piece: Piece,
    end: usize,
    depth: usize,
    kept: bool,
    required: bool,
}

pub(crate) struct Tree {
    pub(crate) format: Format,
    nodes: BoundedVec<Node>,
    depth: usize,
}

impl Tree {
    pub(crate) fn new(format: Format) -> Self {
        Self {
            format,
            nodes: BoundedVec::new(),
            depth: 0,
        }
    }
    pub(crate) fn start(&mut self, piece: Piece, required: bool, f: &mut Fuel) -> Result<usize> {
        if self.depth >= 64 {
            return Err(Limit);
        }
        f.step(1)?;
        let i = self.nodes.len();
        self.nodes.push(
            Node {
                piece,
                end: i + 1,
                depth: self.depth,
                kept: true,
                required,
            },
            f,
        )?;
        f.enter()?;
        self.depth += 1;
        Ok(i)
    }
    pub(crate) fn end(&mut self, i: usize, f: &mut Fuel) -> Result<()> {
        self.nodes[i].end = self.nodes.len();
        self.depth -= 1;
        f.leave()?;
        Ok(())
    }
    pub(crate) fn clear(&mut self, f: &mut Fuel) -> Result<()> {
        while self.depth > 0 {
            self.depth -= 1;
            f.leave()?;
        }
        while self.nodes.pop().is_some() {}
        Ok(())
    }
    pub(crate) fn unclose(&mut self, i: usize) {
        self.nodes[i].piece = match self.nodes[i].piece {
            Pair(left, _) => Pair(left, ""),
            Environment(name) => OpenEnv(name),
            CustomEnv(idx) => OpenCustomEnv(idx),
            other => other,
        };
    }
    pub(crate) fn fixed(&mut self, s: &'static str, f: &mut Fuel) -> Result<()> {
        let i = self.start(Pair(s, ""), true, f)?;
        self.end(i, f)
    }
    pub(crate) fn leaf(&mut self, s: &'static str, f: &mut Fuel) -> Result<()> {
        let i = self.start(Pair(s, ""), false, f)?;
        self.end(i, f)
    }
    pub(crate) fn leaf_piece(&mut self, piece: Piece, required: bool, f: &mut Fuel) -> Result<()> {
        let i = self.start(piece, required, f)?;
        self.end(i, f)
    }
    pub(crate) fn piece(&self, i: usize) -> Piece {
        self.nodes[i].piece
    }
    pub(crate) fn children(&self, parent: Option<usize>) -> impl Iterator<Item = usize> + '_ {
        let (mut i, end) = parent.map_or((0, self.nodes.len()), |p| (p + 1, self.nodes[p].end));
        core::iter::from_fn(move || {
            while i < end {
                let index = i;
                i = self.nodes[index].end;
                if self.nodes[index].kept {
                    return Some(index);
                }
            }
            None
        })
    }
    pub(crate) fn emit(&self, parent: Option<usize>, out: &mut Output<'_>) -> Result<()> {
        let container = parent.map(|i| self.piece(i));
        for (ordinal, i) in self.children(parent).enumerate() {
            if ordinal > 0 && matches!(container, Some(Object | Array | Row)) {
                out.write_char(',')?;
            }
            let piece = self.piece(i);
            if container == Some(Object) {
                if let Field(name) = piece {
                    write!(out, "\"{name}\":")?;
                    self.emit(Some(i), out)?;
                    continue;
                }
                write!(out, "\"t{ordinal}\":")?;
            }
            match piece {
                Pair(left, _) => out.write_str(left)?,
                Field(_) => return Err(Unsafe),
                YamlKey(idx) => write!(out, "k{idx}")?,
                Tag(prefix, local, attr) => write!(
                    out,
                    "<{}{}{local}{attr}>",
                    prefix,
                    if prefix.is_empty() { "" } else { ":" }
                )?,
                Command(cmd) => write!(out, "\\{cmd}")?,
                Environment(name) | OpenEnv(name) => writeln!(out, "\\begin{{{name}}}")?,
                CloseEnv(name) => write!(out, "\n\\end{{{name}}}")?,
                CustomEnv(idx) | OpenCustomEnv(idx) => writeln!(out, "\\begin{{env{idx}}}")?,
                CloseCustomEnv(idx) => write!(out, "\n\\end{{env{idx}}}")?,
                Object => out.write_char('{')?,
                Array => out.write_char('[')?,
                Row => {}
                Part(..) | Page(_) => return Err(Unsafe),
            }
            self.emit(Some(i), out)?;
            match piece {
                Pair(_, right) => out.write_str(right)?,
                Field(_) => return Err(Unsafe),
                YamlKey(_) | OpenEnv(_) | CloseEnv(_) | OpenCustomEnv(_) | CloseCustomEnv(_) => {}
                Tag(prefix, local, _) => write!(
                    out,
                    "</{}{}{local}>",
                    prefix,
                    if prefix.is_empty() { "" } else { ":" }
                )?,
                Command(_) => out.write_char(' ')?,
                Environment(name) => write!(out, "\n\\end{{{name}}}")?,
                CustomEnv(idx) => write!(out, "\n\\end{{env{idx}}}")?,
                Object => out.write_char('}')?,
                Array => out.write_char(']')?,
                Row => out.write_char('\n')?,
                Part(..) | Page(_) => return Err(Unsafe),
            }
        }
        Ok(())
    }
    pub(crate) fn render(&self, f: &mut Fuel, codec: &mut dyn Codec) -> Result<Vec<u8>> {
        self.render_into(&mut Vec::new(), &mut Vec::new(), f, codec)
    }
    fn render_into(
        &self,
        bytes: &mut Vec<u8>,
        part: &mut Vec<u8>,
        f: &mut Fuel,
        codec: &mut dyn Codec,
    ) -> Result<Vec<u8>> {
        f.step(self.nodes.len())?;
        match self.format {
            Format::Pdf => pdf::render(self, bytes, part, f, codec),
            Format::Docx | Format::Xlsx | Format::Pptx => opc::render(self, part, f, codec),
            _ => {
                let mut out = Output::reuse(bytes, f);
                self.emit(None, &mut out)?;
                Ok(out.finish())
            }
        }
    }
    fn level(&self, depth: usize, ids: &mut BoundedVec<usize>, f: &mut Fuel) -> Result<bool> {
        f.step(self.nodes.len() + 1)?;
        while ids.pop().is_some() {}
        let mut i = 0;
        let mut deeper = false;
        while i < self.nodes.len() {
            let node = &self.nodes[i];
            if !node.kept {
                i = node.end;
                continue;
            }
            if node.depth == depth && !node.required {
                ids.push(i, f)?;
            }
            deeper |= node.depth > depth;
            i += 1;
        }
        Ok(deeper)
    }

    pub(crate) fn reduce(
        &mut self,
        mut best: Vec<u8>,
        trials: &mut Trials<'_>,
        fault: Signature,
        f: &mut Fuel,
        codec: &mut dyn Codec,
    ) -> Result<Vec<u8>> {
        let mut ids = BoundedVec::new();
        let mut seen = Vec::new();
        let mut scratch = Vec::new();
        let mut part = Vec::new();
        let mut changed = false;
        let mut depth = 0;
        let mut divisions = 2usize;
        loop {
            trials.check()?;
            let deeper = self.level(depth, &mut ids, f)?;
            let n = ids.len();
            let mut accepted = false;
            let groups = divisions.min(n);
            'cuts: for subset in [false, true] {
                if subset && groups <= 2 {
                    break;
                }
                for k in 0..groups {
                    let start = (k as u64 * n as u64 / groups as u64) as usize;
                    let stop = ((k + 1) as u64 * n as u64 / groups as u64) as usize;
                    for (pos, &id) in ids.iter().enumerate() {
                        self.nodes[id].kept = (start..stop).contains(&pos) == subset;
                    }
                    match self.render_into(&mut scratch, &mut part, f, codec) {
                        Ok(bytes) => {
                            scratch = bytes;
                            if scratch.len() < best.len()
                                && untried(&mut seen, &scratch, f)?
                                && trials.run(&scratch, f)? == Some(fault)
                            {
                                core::mem::swap(&mut best, &mut scratch);
                                accepted = true;
                                break 'cuts;
                            }
                        }
                        Err(Unsafe) => {}
                        Err(e) => return Err(e),
                    }
                    for &id in ids.iter() {
                        self.nodes[id].kept = true;
                    }
                }
            }
            if accepted {
                changed = true;
                divisions = (groups - 1).max(2);
            } else if groups < n {
                divisions = groups * 2;
            } else if deeper {
                depth += 1;
                divisions = 2;
            } else if changed && depth > 0 {
                depth = 0;
                divisions = 2;
                changed = false;
            } else {
                return Ok(best);
            }
        }
    }
}

fn untried(seen: &mut Vec<[u8; 32]>, bytes: &[u8], f: &mut Fuel) -> Result<bool> {
    f.step(bytes.len() + 1)?;
    let hash = Sha256::digest(bytes).into_bytes();
    let Err(pos) = seen.binary_search(&hash) else {
        return Ok(false);
    };
    reserve_bounded(seen, 1, f)?;
    seen.insert(pos, hash);
    Ok(true)
}
