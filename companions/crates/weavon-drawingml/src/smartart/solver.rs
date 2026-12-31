use super::*;
use crate::{
    Matrix2D,
    guides::Guides,
    presets,
    transform::{map_op, text_body},
};
use weavon_base::math;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Algorithm {
    Linear,
    Snake,
    HierChild,
    HierRoot,
    Cycle,
    Pyramid,
    Connector,
    Composite,
}
#[derive(Clone, Copy)]
struct Style<'a> {
    shape: &'a str,
    width: Option<i64>,
    height: Option<i64>,
    font: i32,
    gap: Option<i64>,
    vertical: bool,
    reverse: bool,
    start: f64,
}
impl Default for Style<'_> {
    fn default() -> Self {
        Self {
            shape: "rect",
            width: None,
            height: None,
            font: 1800,
            gap: None,
            vertical: false,
            reverse: false,
            start: -90.,
        }
    }
}
struct Item<'a> {
    id: &'a str,
    assistant: bool,
    text: String,
    parent: Option<usize>,
    rank: usize,
    order: i64,
    style: Style<'a>,
    rect: Rect,
}
pub(super) struct Graph<'a> {
    ids: BoundedVec<(&'a str, usize)>,
    nodes: BoundedVec<Item<'a>>,
    links: BoundedVec<(usize, usize)>,
    depth: usize,
    algorithm: Option<Algorithm>,
    size: Point,
}
impl<'a> Graph<'a> {
    pub(super) fn read(data: Node<'a>, size: Point, f: &mut Fuel) -> Result<Self> {
        let points = data
            .find("ptLst")
            .ok_or(InvalidGeometry("diagram points"))?;
        let mut nodes: BoundedVec<Item<'a>> = BoundedVec::new();
        let mut ids = BoundedVec::new();
        for n in points
            .children()
            .filter(|n| n.name() == "pt" && matches!(n.get("type"), "" | "node" | "asst"))
        {
            let id = n.get("modelId");
            f.step((id.len() + 1).saturating_mul(14))?;
            if nodes.len() >= 4096 {
                return Err(InvalidGeometry("diagram point limit"));
            }
            if id.is_empty() {
                return Err(InvalidGeometry("diagram id"));
            }
            ids.push((id, nodes.len()), f)?;
            let text = n.words(f)?;
            nodes.push(
                Item {
                    id,
                    assistant: n.get("type") == "asst",
                    text,
                    parent: None,
                    rank: 0,
                    order: nodes.len() as i64,
                    style: Style::default(),
                    rect: [0; 4],
                },
                f,
            )?;
        }
        if nodes.is_empty() {
            return Err(InvalidGeometry("empty diagram"));
        }
        ids.sort_unstable();
        if ids.windows(2).any(|p| p[0].0 == p[1].0) {
            return Err(InvalidGeometry("diagram id"));
        }
        let mut links = BoundedVec::new();
        if let Some(connections) = data.find("cxnLst") {
            for (k, c) in connections
                .children()
                .filter(|c| {
                    c.name() == "cxn" && matches!(c.get("type"), "" | "parOf" | "presParOf")
                })
                .enumerate()
            {
                if k >= 4096 {
                    return Err(InvalidGeometry("diagram link limit"));
                }
                let src = c.get("srcId");
                let dst = c.get("destId");
                f.step(14usize.saturating_mul(src.len() + dst.len() + 2))?;
                let index = |id: &str| {
                    ids.binary_search_by_key(&id, |p| p.0)
                        .ok()
                        .map(|i| ids[i].1)
                };
                let parent = index(src);
                if let Some(j) = index(dst) {
                    nodes[j].order = c.int("srcOrd", nodes[j].order);
                    if let Some(i) = parent {
                        links.push((i, j), f)?;
                    }
                }
            }
        }
        let depth = rank_nodes(&mut nodes, &links, f)?;
        Ok(Self {
            ids,
            nodes,
            links,
            depth,
            algorithm: None,
            size,
        })
    }
    pub(super) fn matches_cache(&self, tree: Node<'_>, f: &mut Fuel) -> Result<bool> {
        let mut matched = BoundedVec::new();
        for _ in &*self.nodes {
            matched.push(false, f)?;
        }
        for (i, shape) in tree
            .all()
            .filter(|s| {
                matches!(s.name(), "sp" | "pic" | "wsp")
                    || (s.name() == "cxnSp" && text_body(*s).is_some())
            })
            .enumerate()
        {
            f.step(1)?;
            let j = if let Some(id) = shape.attr("modelId") {
                f.step((id.len() + 1).saturating_mul(14))?;
                let Ok(index) = self.ids.binary_search_by_key(&id, |p| p.0) else {
                    return Ok(false);
                };
                self.ids[index].1
            } else {
                i
            };
            let Some(node) = self.nodes.get(j) else {
                return Ok(false);
            };
            let text = text_body(shape)
                .map(|body| body.words(f))
                .transpose()?
                .unwrap_or_default();
            if matched[j] || text != node.text {
                return Ok(false);
            }
            matched[j] = true;
        }
        Ok(matched.iter().all(|v| *v))
    }
    fn arrange(&mut self, f: &mut Fuel) -> Result<()> {
        let n = self.nodes.len();
        let mut order = BoundedVec::new();
        for (i, node) in self.nodes.iter().enumerate() {
            f.step(1 + node.id.len() * 13)?;
            order.push(i, f)?;
        }
        let alg = self.algorithm.unwrap_or(Algorithm::Composite);
        let hierarchy = matches!(alg, Algorithm::HierRoot | Algorithm::HierChild);
        order.sort_unstable_by_key(|&i| {
            let node = &self.nodes[i];
            (
                if hierarchy { node.rank } else { 0 },
                node.parent,
                node.order,
                node.id,
            )
        });
        let direction = self.nodes[0].style;
        let mut bands = BoundedVec::new();
        let mut leaves = 0;
        if hierarchy {
            f.step(3 * n)?;
            for _ in 0..n {
                bands.push(Band::default(), f)?;
            }
            for &i in order.iter().rev() {
                let width = bands[i].width.max(1);
                bands[i].width = width;
                if let Some(parent) = self.nodes[i].parent {
                    bands[parent].width += width
                } else {
                    leaves += width
                }
            }
            let mut root = 0;
            for &i in order.iter() {
                let width = bands[i].width;
                let cursor = if let Some(parent) = self.nodes[i].parent {
                    &mut bands[parent].cursor
                } else {
                    &mut root
                };
                let left = *cursor;
                *cursor += width;
                bands[i].left = left;
                bands[i].cursor = left;
            }
        }
        let (w, h) = self.size;
        for (k, &idx) in order.iter().enumerate() {
            f.step(1)?;
            let node = &mut self.nodes[idx];
            let style = node.style;
            let pos = if direction.reverse { n - k - 1 } else { k };
            let vertical = direction.vertical;
            let cell = match alg {
                Algorithm::Linear | Algorithm::Connector => {
                    if vertical {
                        grid(w, h, 1, n, 0, pos)
                    } else {
                        grid(w, h, n, 1, pos, 0)
                    }
                }
                Algorithm::Cycle if n > 1 => {
                    let angle = direction.start + 360. * pos as f64 / n as f64;
                    let (s, c) = math::sin_cos_degrees(angle);
                    let chord = math::sin_cos_degrees(180. / n as f64).0;
                    let side = round(w.min(h) as f64 * chord / (math::sqrt(2.) + chord)) - 1;
                    let side = side.max(0);
                    let x = round((1. + c) * (w - side) as f64 / 2.);
                    let y = round((1. + s) * (h - side) as f64 / 2.);
                    [x, y, side, side]
                }
                Algorithm::Cycle => [0, 0, w, h],
                Algorithm::Pyramid => {
                    let mut r = grid(w, h, 1, n, 0, pos);
                    r[2] = w * (pos + 1) as i64 / n as i64;
                    r[0] = (w - r[2]) / 2;
                    r
                }
                Algorithm::HierRoot | Algorithm::HierChild => {
                    let rank = if direction.reverse {
                        self.depth - node.rank
                    } else {
                        node.rank
                    };
                    let band = &bands[idx];
                    let (u, v) = if vertical { (w, h) } else { (h, w) };
                    let [_, y, a, b] = grid(u, v, leaves, self.depth + 1, 0, rank);
                    let mid = u * (2 * band.left + band.width) as i64 / (2 * leaves) as i64;
                    let x = mid - a / 2;
                    if vertical { [x, y, a, b] } else { [y, x, b, a] }
                }
                Algorithm::Snake | Algorithm::Composite => {
                    let columns = 1 + (n - 1).isqrt();
                    let rows = n.div_ceil(columns);
                    let row = pos / columns;
                    let mut column = pos % columns;
                    if alg == Algorithm::Snake && row % 2 == 1 {
                        column = columns - column - 1
                    }
                    if vertical {
                        grid(w, h, rows, columns, row, column)
                    } else {
                        grid(w, h, columns, rows, column, row)
                    }
                }
            };
            let [x, y, a, b] = cell;
            let gap = style.gap.unwrap_or(a.min(b) / 10).clamp(0, a.min(b) / 2);
            let dw = style.width.unwrap_or(a - gap).clamp(0, a - gap);
            let dh = style.height.unwrap_or(b - gap).clamp(0, b - gap);
            node.rect = [x + (a - dw) / 2, y + (b - dh) / 2, dw, dh];
        }
        Ok(())
    }
}
#[derive(Default)]
struct Band {
    left: usize,
    width: usize,
    cursor: usize,
}

fn rank_nodes(nodes: &mut [Item<'_>], links: &[(usize, usize)], f: &mut Fuel) -> Result<usize> {
    let mut incoming = BoundedVec::new();
    let mut children = BoundedVec::new();
    let mut queue = BoundedVec::new();
    for _ in &*nodes {
        f.step(1)?;
        incoming.push(0usize, f)?;
        children.push(BoundedVec::new(), f)?;
    }
    for &(i, j) in links {
        f.step(1)?;
        children[i].push(j, f)?;
        incoming[j] += 1;
    }
    for (i, &count) in incoming.iter().enumerate() {
        if count == 0 {
            queue.push(i, f)?
        }
    }
    let mut depth = 0;
    let mut seen = 0;
    while let Some(i) = queue.pop() {
        seen += 1;
        for &j in &*children[i] {
            f.step(1)?;
            let rank = nodes[i].rank + 1;
            if rank > nodes[j].rank {
                nodes[j].rank = rank;
                nodes[j].parent = Some(i);
                depth = depth.max(rank);
            }
            incoming[j] -= 1;
            if incoming[j] == 0 {
                queue.push(j, f)?
            }
        }
    }
    if seen != nodes.len() {
        return Err(InvalidGeometry("cyclic diagram hierarchy"));
    }
    Ok(depth)
}
fn grid(w: i64, h: i64, cols: usize, rows: usize, i: usize, j: usize) -> Rect {
    let x = w * i as i64 / cols as i64;
    let y = h * j as i64 / rows as i64;
    [
        x,
        y,
        w * (i + 1) as i64 / cols as i64 - x,
        h * (j + 1) as i64 / rows as i64 - y,
    ]
}
fn matches_condition(n: Node<'_>, pos: usize, count: usize, depth: usize) -> bool {
    let actual = match n.get("func") {
        "pos" => pos + 1,
        "revPos" => count - pos,
        "depth" => depth,
        "posEven" => usize::from(pos % 2 == 1),
        "posOdd" => usize::from(pos.is_multiple_of(2)),
        _ => count,
    };
    let v = n.int("val", 0).clamp(0, 4097) as usize;
    match n.get("op") {
        "gt" => actual > v,
        "gte" => actual >= v,
        "lt" => actual < v,
        "lte" => actual <= v,
        "neq" => actual != v,
        _ => actual == v,
    }
}
fn select(n: Node<'_>, index: usize, assistant: bool) -> bool {
    if let Some(types) = n.attr("ptType")
        && !types.split_ascii_whitespace().any(|s| match s {
            "all" => true,
            "asst" => assistant,
            "node" | "nonAsst" | "norm" => !assistant,
            _ => false,
        })
    {
        return false;
    }
    let start = n.int("st", 1).clamp(1, 4097) as usize - 1;
    let step = n.int("step", 1).clamp(1, 4097) as usize;
    let count = n.int("cnt", 0).clamp(0, 4097) as usize;
    if index < start {
        return false;
    }
    let relative = index - start;
    relative.is_multiple_of(step) && (count == 0 || relative / step < count)
}
impl<'a> Graph<'a> {
    fn interpret(&mut self, node: Node<'a>, i: usize, f: &mut Fuel) -> Result<()> {
        for n in node.children() {
            f.step(1)?;
            match n.name() {
                "choose" => {
                    for choice in n.children() {
                        f.step(1)?;
                        if choice.name() == "else"
                            || matches_condition(choice, i, self.nodes.len(), self.nodes[i].rank)
                        {
                            nested(f, |f| self.interpret(choice, i, f))?;
                            break;
                        }
                    }
                }
                "forEach" if !select(n, i, self.nodes[i].assistant) => continue,
                "layoutNode" | "forEach" | "constrLst" | "ruleLst" => {
                    nested(f, |f| self.interpret(n, i, f))?
                }
                "alg" => {
                    let alg = match n.get("type") {
                        "lin" => Algorithm::Linear,
                        "snake" => Algorithm::Snake,
                        "hierChild" => Algorithm::HierChild,
                        "hierRoot" => Algorithm::HierRoot,
                        "cycle" => Algorithm::Cycle,
                        "pyra" => Algorithm::Pyramid,
                        "conn" => Algorithm::Connector,
                        "composite" => Algorithm::Composite,
                        "sp" | "tx" => continue,
                        _ => return Err(InvalidGeometry("diagram algorithm")),
                    };
                    if self.algorithm.is_none() || self.algorithm == Some(Algorithm::Composite) {
                        self.algorithm = Some(alg)
                    }
                    let style = &mut self.nodes[i].style;
                    style.vertical = alg == Algorithm::HierRoot;
                    for p in n.children() {
                        f.step(1)?;
                        match p.get("type") {
                            "linDir" | "flowDir" | "grDir" => {
                                style.vertical =
                                    matches!(p.get("val"), "fromT" | "fromB" | "vert" | "t" | "b");
                                style.reverse =
                                    matches!(p.get("val"), "fromR" | "fromB" | "r" | "b")
                            }
                            "stAng" => style.start = p.int("val", 0).rem_euclid(360) as f64,
                            _ => {}
                        }
                    }
                }
                "shape" => {
                    if !matches!(n.get("type"), "" | "none" | "conn") {
                        self.nodes[i].style.shape = n.get("type")
                    }
                }
                "constr" | "rule" => {
                    let style = &mut self.nodes[i].style;
                    let num = |key: &str| n.get(key).parse::<f64>().ok().filter(|x| x.is_finite());
                    let (w, h) = self.size;
                    let base = match n.get("refType") {
                        "w" => w as f64 / 36000.,
                        "h" => h as f64 / 36000.,
                        "primFontSz" => style.font as f64 / 100.,
                        _ => 0.,
                    };
                    let v = num("val").unwrap_or(base) * num("fact").unwrap_or(1.);
                    let v = num("max").map_or(v, |m| v.min(m)).max(0.);
                    let length = |current: Option<i64>| {
                        let x = round(v * 36000.);
                        Some(match (n.get("op"), current) {
                            ("gte", Some(c)) => x.max(c),
                            ("lte", Some(c)) => x.min(c),
                            _ => x,
                        })
                    };
                    match n.get("type") {
                        "w" => style.width = length(style.width),
                        "h" => style.height = length(style.height),
                        "sp" | "sibSp" | "secSibSp" => style.gap = length(style.gap),
                        "primFontSz" | "secFontSz" => {
                            style.font = round(v * 100.).clamp(1, 400000) as i32
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
}
fn fit(item: &Item<'_>, measurer: &mut dyn LabelMeasurer, f: &mut Fuel) -> Result<i32> {
    let mut lo = 0;
    let mut hi = item.style.font;
    while lo < hi {
        f.step(1 + item.text.len())?;
        let size = (lo + hi + 1) / 2;
        let (w, h) = measurer.measure_text_emu(&item.text, "Calibri", size, false, false, f)?;
        if w < 0 || h < 0 {
            return Err(InvalidGeometry("text metrics"));
        }
        if w <= item.rect[2] && h <= item.rect[3] {
            lo = size
        } else {
            hi = size - 1
        }
    }
    Ok(lo.max(1))
}
fn edge([x, y, w, h]: Rect, other: Rect) -> Point {
    let (cx, cy) = (x + w / 2, y + h / 2);
    let (dx, dy) = (other[0] + other[2] / 2 - cx, other[1] + other[3] / 2 - cy);
    let ratio = |d: i64, length: i64| {
        if d == 0 {
            1.
        } else {
            length as f64 / (2. * d.abs() as f64)
        }
    };
    let t = ratio(dx, w).min(ratio(dy, h));
    (cx + round(t * dx as f64), cy + round(t * dy as f64))
}
pub(super) fn solve<'a>(
    mut graph: Graph<'a>,
    layout: Node<'a>,
    theme: &ThemePalette,
    measurer: &mut dyn LabelMeasurer,
    f: &mut Fuel,
) -> Result<EvaluatedDrawing> {
    let size = graph.size;
    for i in 0..graph.nodes.len() {
        f.step(1)?;
        graph.interpret(layout, i, f)?
    }
    graph.arrange(f)?;
    let mut out = EvaluatedDrawing::new(frame(size)?);
    if graph.links.is_empty() && graph.nodes.len() > 1 {
        for i in 1..graph.nodes.len() {
            f.step(1)?;
            graph.links.push((i - 1, i), f)?
        }
        if graph.algorithm == Some(Algorithm::Cycle) {
            graph.links.push((graph.nodes.len() - 1, 0), f)?
        }
    }
    for &(a, b) in graph.links.iter() {
        f.step(1)?;
        let (r, s) = (graph.nodes[a].rect, graph.nodes[b].rect);
        let (x, y) = edge(r, s);
        let (l, t) = edge(s, r);
        let mut path = EvaluatedPath::new(None, Some(theme.colors[0]));
        if graph.algorithm == Some(Algorithm::Connector) && a.abs_diff(b) > 1 {
            let vertical = graph.nodes[0].style.vertical;
            let start = |r: Rect| {
                if vertical {
                    (r[0] + r[2], r[1] + r[3] / 2)
                } else {
                    (r[0] + r[2] / 2, r[1])
                }
            };
            let (sx, sy) = start(r);
            let (tx, ty) = start(s);
            path.push(PathOp::MoveTo(sx, sy), f)?;
            if vertical {
                path.push(PathOp::LineTo(size.0, sy), f)?;
                path.push(PathOp::LineTo(size.0, ty), f)?;
            } else {
                path.push(PathOp::LineTo(sx, 0), f)?;
                path.push(PathOp::LineTo(tx, 0), f)?;
            }
            path.push(PathOp::LineTo(tx, ty), f)?;
        } else {
            path.push(PathOp::MoveTo(x, y), f)?;
            path.push(PathOp::LineTo(l, t), f)?;
        }
        out.paths.push(path, f)?;
    }
    for (i, item) in graph.nodes.into_vec().into_iter().enumerate() {
        f.step(1)?;
        let [x, y, w, h] = item.rect;
        let first = out.paths.len();
        let matrix = Matrix2D::translation(x, y);
        presets::evaluate(item.style.shape, &Guides::new((w, h))?, &mut out, f)?;
        for path in &mut out.paths[first..] {
            if path.fill.is_some() {
                path.fill = Some(theme.colors[4 + i % 6])
            }
            for op in path.ops.iter_mut() {
                f.step(1)?;
                *op = map_op(matrix, *op)?
            }
        }
        let font = fit(&item, measurer, f)?;
        out.labels.push(
            EvaluatedLabel {
                text: item.text,
                rect_emu: item.rect,
                size_hundredths_pt: font,
                rotation_60k: 0,
            },
            f,
        )?;
    }
    Ok(out)
}
