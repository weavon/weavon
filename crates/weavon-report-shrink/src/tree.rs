use crate::{Codec, Format, Limit, Result, ShrinkError, Signature, Trials, Unsafe, opc, pdf};
use alloc::vec::Vec;
use weavon_base::{BoundedVec, Fuel, hash::Sha256, reserve_bounded};

pub(crate) struct Output<'a> {
    pub(crate) bytes: Vec<u8>,
    pub(crate) fuel: &'a mut Fuel,
    err: Option<ShrinkError>,
}
impl<'a> Output<'a> {
    pub(crate) fn new(fuel: &'a mut Fuel) -> Self {
        Self {
            bytes: Vec::new(),
            fuel,
            err: None,
        }
    }
    pub(crate) fn reuse(bytes: &mut Vec<u8>, fuel: &'a mut Fuel) -> Self {
        bytes.clear();
        Self {
            bytes: core::mem::take(bytes),
            fuel,
            err: None,
        }
    }
    #[inline(never)]
    pub(crate) fn raw(&mut self, data: &[u8]) {
        if self.err.is_some() {
            return;
        }
        if self.fuel.step(data.len()).is_err() {
            self.err = Some(Limit);
            return;
        }
        let space = self.bytes.capacity() - self.bytes.len();
        if data.len() > space {
            let growth = self.bytes.capacity().min(self.fuel.bytes_left());
            if reserve_bounded(&mut self.bytes, data.len().max(space + growth), self.fuel).is_err()
            {
                self.err = Some(Limit);
                return;
            }
        }
        self.bytes.extend_from_slice(data);
    }
    pub(crate) fn push(&mut self, s: &str) {
        self.raw(s.as_bytes());
    }
    pub(crate) fn byte(&mut self, b: u8) {
        self.raw(&[b]);
    }
    #[inline(never)]
    pub(crate) fn uint(&mut self, mut n: usize) {
        let mut buf = [0u8; 20];
        let mut i = buf.len();
        loop {
            i -= 1;
            buf[i] = b'0' + (n % 10) as u8;
            n /= 10;
            if n == 0 {
                break;
            }
        }
        self.raw(&buf[i..]);
    }
    #[inline(never)]
    pub(crate) fn uint10(&mut self, mut n: usize) {
        let mut buf = [b'0'; 10];
        let mut i = 10;
        while i > 0 && n > 0 {
            i -= 1;
            buf[i] = b'0' + (n % 10) as u8;
            n /= 10;
        }
        self.raw(&buf);
    }
    pub(crate) fn open_tag(&mut self, prefix: &str, local: &str, attr: &str) {
        self.byte(b'<');
        if !prefix.is_empty() {
            self.push(prefix);
            self.byte(b':');
        }
        self.push(local);
        self.push(attr);
    }
    pub(crate) fn close_tag(&mut self, prefix: &str, local: &str) {
        self.push("</");
        if !prefix.is_empty() {
            self.push(prefix);
            self.byte(b':');
        }
        self.push(local);
        self.byte(b'>');
    }
    pub(crate) fn finish(self) -> Result<Vec<u8>> {
        if let Some(err) = self.err {
            Err(err)
        } else {
            Ok(self.bytes)
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Piece {
    Pair(&'static str, &'static str),
    Quoted(&'static str),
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

pub(crate) struct Children<'a> {
    nodes: &'a [Node],
    cur: usize,
    end: usize,
}

impl Iterator for Children<'_> {
    type Item = usize;

    fn next(&mut self) -> Option<usize> {
        while self.cur < self.end {
            let index = self.cur;
            self.cur = self.nodes[index].end;
            if self.nodes[index].kept {
                return Some(index);
            }
        }
        None
    }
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
    #[inline(never)]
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
        self.leaf_piece(Pair(s, ""), true, f)
    }
    pub(crate) fn leaf(&mut self, s: &'static str, f: &mut Fuel) -> Result<()> {
        self.leaf_piece(Pair(s, ""), false, f)
    }
    #[inline(never)]
    pub(crate) fn leaf_piece(&mut self, piece: Piece, required: bool, f: &mut Fuel) -> Result<()> {
        let i = self.start(piece, required, f)?;
        self.end(i, f)
    }
    pub(crate) fn piece(&self, i: usize) -> Piece {
        self.nodes[i].piece
    }
    pub(crate) fn children(&self, parent: Option<usize>) -> Children<'_> {
        let (cur, end) = parent.map_or((0, self.nodes.len()), |p| (p + 1, self.nodes[p].end));
        Children {
            nodes: &self.nodes,
            cur,
            end,
        }
    }
    #[inline(never)]
    pub(crate) fn emit(&self, parent: Option<usize>, out: &mut Output<'_>) -> Result<()> {
        let container = parent.map(|i| self.piece(i));
        for (ordinal, i) in self.children(parent).enumerate() {
            if ordinal > 0 && matches!(container, Some(Object | Array | Row)) {
                out.byte(b',');
            }
            let piece = self.piece(i);
            if container == Some(Object) {
                if let Field(name) = piece {
                    out.byte(b'"');
                    out.push(name);
                    out.push("\":");
                    self.emit(Some(i), out)?;
                    continue;
                }
                out.push("\"t");
                out.uint(ordinal);
                out.push("\":");
            }
            match piece {
                Pair(left, _) => out.push(left),
                Quoted(s) => {
                    out.byte(b'"');
                    out.push(s);
                    out.byte(b'"');
                }
                Field(_) | Part(..) | Page(_) => return Err(Unsafe),
                YamlKey(idx) => {
                    out.byte(b'k');
                    out.uint(usize::from(idx));
                }
                Tag(prefix, local, attr) => {
                    out.open_tag(prefix, local, attr);
                    out.byte(b'>');
                }
                Command(cmd) => {
                    out.byte(b'\\');
                    out.push(cmd);
                }
                Environment(name) | OpenEnv(name) => {
                    out.push("\\begin{");
                    out.push(name);
                    out.push("}\n");
                }
                CloseEnv(name) => {
                    out.push("\n\\end{");
                    out.push(name);
                    out.byte(b'}');
                }
                CustomEnv(idx) | OpenCustomEnv(idx) => {
                    out.push("\\begin{env");
                    out.uint(usize::from(idx));
                    out.push("}\n");
                }
                CloseCustomEnv(idx) => {
                    out.push("\n\\end{env");
                    out.uint(usize::from(idx));
                    out.byte(b'}');
                }
                Object => out.byte(b'{'),
                Array => out.byte(b'['),
                Row => {}
            }
            self.emit(Some(i), out)?;
            match piece {
                Pair(_, right) => out.push(right),
                Tag(prefix, local, _) => out.close_tag(prefix, local),
                Command(_) => out.byte(b' '),
                Environment(name) => {
                    out.push("\n\\end{");
                    out.push(name);
                    out.byte(b'}');
                }
                CustomEnv(idx) => {
                    out.push("\n\\end{env");
                    out.uint(usize::from(idx));
                    out.byte(b'}');
                }
                Object => out.byte(b'}'),
                Array => out.byte(b']'),
                Row => out.byte(b'\n'),
                _ => {}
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
                out.finish()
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
