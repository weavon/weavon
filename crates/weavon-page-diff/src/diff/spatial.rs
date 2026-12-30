use super::*;
pub(super) const ATTR_DIMS: usize = 10;
pub(super) const ATTR_EPS: [f64; ATTR_DIMS] =
    [1e-9, 1e-9, 1e-9, 1e-9, 1e-6, 1e-6, 1e-6, 1e-6, 1e-6, 1e-6];
pub(super) const DIRECT_SUBTRACTION_LIMIT: f64 = 1e6;

pub(super) fn atom_attr_vec(atom: &PageAtom, fuel: &mut Fuel) -> Result<[f64; ATTR_DIMS]> {
    let l = atom.linear_transform();
    let p = atom.canonical_point();
    let b = atom.bbox_pt();
    let max_coord = p
        .x()
        .abs()
        .max(p.y().abs())
        .max(b.x0().abs())
        .max(b.y0().abs())
        .max(b.x1().abs())
        .max(b.y1().abs());
    let (rx0, ry0, rx1, ry1) = if max_coord < DIRECT_SUBTRACTION_LIMIT {
        (
            normalize_zero(b.x0() - p.x()),
            normalize_zero(b.y0() - p.y()),
            normalize_zero(b.x1() - p.x()),
            normalize_zero(b.y1() - p.y()),
        )
    } else {
        fuel.step(32)?;
        let px = ExactDec::from_wire_f64(p.x());
        let py = ExactDec::from_wire_f64(p.y());
        (
            normalize_zero(ExactDec::from_wire_f64(b.x0()).sub(&px).to_f64()),
            normalize_zero(ExactDec::from_wire_f64(b.y0()).sub(&py).to_f64()),
            normalize_zero(ExactDec::from_wire_f64(b.x1()).sub(&px).to_f64()),
            normalize_zero(ExactDec::from_wire_f64(b.y1()).sub(&py).to_f64()),
        )
    };
    let (k0, k1) = match atom {
        PageAtom::GlyphRun {
            font_size_pt,
            advance_pt,
            ..
        } => (normalize_zero(*font_size_pt), normalize_zero(*advance_pt)),
        PageAtom::VectorPath { paint_op, .. } => (
            normalize_zero(paint_op.stroke_width_pt().unwrap_or(0.0)),
            0.0,
        ),
        PageAtom::RasterImage { effective_dpi, .. } => (normalize_zero(*effective_dpi), 0.0),
        PageAtom::Clip { .. } => (0.0, 0.0),
    };
    Ok([
        normalize_zero(l[0]),
        normalize_zero(l[1]),
        normalize_zero(l[2]),
        normalize_zero(l[3]),
        rx0,
        ry0,
        rx1,
        ry1,
        k0,
        k1,
    ])
}

#[inline(never)]
pub(super) fn maximize_same(
    ctx: &MatchContext<'_>,
    free_inputs: &[usize],
    free_refs: &[usize],
    pairs: &mut [Option<(usize, PairClassification)>],
    used: &mut [bool],
    fuel: &mut Fuel,
) -> Result<()> {
    let r = ctx.tolerance_pt.value().next_up();
    let strip = |x: f64| normalize_zero((x / r).floor());
    let point = |j: usize| ctx.reference_atoms[j].canonical_point();
    let mut remaining = free_refs.len();
    for (&i, &j) in free_inputs.iter().zip(free_refs) {
        let a = ctx.input_atoms[i].canonical_point();
        let b = point(j);
        if (a.x() - b.x()).abs() <= r
            && (a.y() - b.y()).abs() <= r
            && let Some(cls @ PairClassification::Same { .. }) = ctx.classify_pair(i, j, fuel)?
        {
            pairs[i] = Some((j, cls));
            used[j] = true;
            remaining -= 1;
        }
    }
    if remaining == 0 || free_inputs.iter().all(|&i| pairs[i].is_some()) {
        return Ok(());
    }
    let mut index = BoundedVec::new();
    let mut owner = BoundedVec::new();
    let mut parent = BoundedVec::new();
    index.try_reserve_exact(used.len(), fuel)?;
    owner.try_reserve_exact(used.len(), fuel)?;
    parent.try_reserve_exact(used.len(), fuel)?;
    for j in 0..used.len() {
        index.push(j, fuel)?;
        owner.push(usize::MAX, fuel)?;
        parent.push(None, fuel)?;
    }
    for (i, pair) in pairs.iter().enumerate() {
        if let Some((j, _)) = pair {
            owner[*j] = i;
        }
    }
    charge_sort_steps(index.len(), fuel)?;
    weavon_base::sort::sort_usize_by(&mut index, &|a, b| {
        strip(point(a).x())
            .total_cmp(&strip(point(b).x()))
            .then_with(|| point(a).y().total_cmp(&point(b).y()))
            .then(a.cmp(&b))
    });
    let levels = index.len().ilog2() as usize + 1;
    let mut queue = BoundedVec::new();
    let mut visited = BoundedVec::new();
    for &start in free_inputs {
        if remaining == 0 {
            break;
        }
        if pairs[start].is_some() {
            continue;
        }
        queue.push(start, fuel)?;
        let mut head = 0;
        'search: while head < queue.len() {
            let i = queue[head];
            head += 1;
            let p = ctx.input_atoms[i].canonical_point();
            let x0 = strip((p.x() - r).next_down());
            let x1 = strip((p.x() + r).next_up());
            let y0 = (p.y() - r).next_down();
            let y1 = (p.y() + r).next_up();
            fuel.step(levels)?;
            let mut pos = index.partition_point(|&j| strip(point(j).x()) < x0);
            while pos < index.len() {
                let col = strip(point(index[pos]).x());
                if col > x1 {
                    break;
                }
                fuel.step(2 * levels)?;
                let end = pos + index[pos..].partition_point(|&j| strip(point(j).x()) <= col);
                let lo = pos + index[pos..end].partition_point(|&j| point(j).y() < y0);
                for &j in &index[lo..end] {
                    fuel.step(1)?;
                    if point(j).y() > y1 {
                        break;
                    }
                    if parent[j].is_some() || owner[j] == i {
                        continue;
                    }
                    let Some(cls @ PairClassification::Same { .. }) =
                        ctx.classify_pair(i, j, fuel)?
                    else {
                        continue;
                    };
                    parent[j] = Some((i, cls));
                    visited.push(j, fuel)?;
                    if owner[j] != usize::MAX {
                        queue.push(owner[j], fuel)?;
                        continue;
                    }
                    used[j] = true;
                    remaining -= 1;
                    let mut v = j;
                    while let Some((u, cls)) = parent[v] {
                        owner[v] = u;
                        let Some((previous, _)) = pairs[u].replace((v, cls)) else {
                            break;
                        };
                        v = previous;
                    }
                    break 'search;
                }
                pos = end;
            }
        }
        while queue.pop().is_some() {}
        while let Some(j) = visited.pop() {
            parent[j] = None;
        }
    }
    Ok(())
}

#[inline(never)]
pub(super) fn match_bucket_attr_kdtree(
    in_indices: &[usize],
    ref_indices: &[usize],
    ctx: &MatchContext<'_>,
    matched_ref_for_in: &mut [Option<(usize, PairClassification)>],
    ref_used: &mut [bool],
    fuel: &mut Fuel,
) -> Result<()> {
    if in_indices.len() == 1 && ref_indices.len() == 1 {
        let ii = in_indices[0];
        let jj = ref_indices[0];
        if let Some(cls) = ctx.classify_pair(ii, jj, fuel)? {
            matched_ref_for_in[ii] = Some((jj, cls));
            ref_used[jj] = true;
        }
        return Ok(());
    }

    let mut ref_attrs: BoundedVec<[f64; ATTR_DIMS]> = BoundedVec::new();
    ref_attrs.try_reserve_exact(ref_indices.len(), fuel)?;
    for &jj in ref_indices {
        fuel.step(1)?;
        ref_attrs.push(atom_attr_vec(&ctx.reference_atoms[jj], fuel)?, fuel)?;
    }

    let mut tree = AttrKdTree::build(ref_indices, &ref_attrs, ctx.reference_atoms, fuel)?;

    for &ii in in_indices {
        if tree.alive_count() == 0 {
            break;
        }
        let p = ctx.input_atoms[ii].canonical_point();
        let query = KdQuery {
            qx: p.x(),
            qy: p.y(),
            q_attrs: atom_attr_vec(&ctx.input_atoms[ii], fuel)?,
            in_idx: ii,
        };
        if let Some((nid, cls)) = tree.nearest_within(&query, ctx, fuel)? {
            let jj = tree.ref_index(nid);
            tree.mark_dead(nid);
            matched_ref_for_in[ii] = Some((jj, cls));
            ref_used[jj] = true;
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy)]
pub(super) struct AttrKdNode {
    pub(super) ref_idx: usize,
    pub(super) x: f64,
    pub(super) y: f64,
    pub(super) order: u64,
    pub(super) min_x: f64,
    pub(super) max_x: f64,
    pub(super) min_y: f64,
    pub(super) max_y: f64,
    pub(super) min_a: [f64; ATTR_DIMS],
    pub(super) max_a: [f64; ATTR_DIMS],
    pub(super) alive: bool,
    pub(super) alive_count: u32,
    pub(super) min_alive_order: u64,
    pub(super) left: u32,
    pub(super) right: u32,
    pub(super) parent: u32,
}

pub(super) const NO_NODE: u32 = u32::MAX;

pub(super) struct KdQuery {
    pub(super) qx: f64,
    pub(super) qy: f64,
    pub(super) q_attrs: [f64; ATTR_DIMS],
    pub(super) in_idx: usize,
}

pub(super) struct AttrKdTree {
    pub(super) nodes: BoundedVec<AttrKdNode>,
    pub(super) root: u32,
}

impl AttrKdTree {
    fn build(
        ref_indices: &[usize],
        ref_attrs: &[[f64; ATTR_DIMS]],
        reference_atoms: &[PageAtom],
        fuel: &mut Fuel,
    ) -> Result<Self> {
        let n = ref_indices.len();
        let mut work: BoundedVec<usize> = BoundedVec::new();
        work.try_reserve_exact(n, fuel)?;
        for local_idx in 0..n {
            work.push(local_idx, fuel)?;
        }

        let mut nodes: BoundedVec<AttrKdNode> = BoundedVec::new();
        nodes.try_reserve_exact(n, fuel)?;
        let mut stack: BoundedVec<(usize, usize, u8, u32, bool)> = BoundedVec::new();
        let max_stack = (n.max(1).ilog2() as usize + 6) * 2;
        stack.try_reserve_exact(max_stack, fuel)?;
        stack.push((0, n, 0, NO_NODE, false), fuel)?;

        let mut root = NO_NODE;
        let mut build_order: BoundedVec<u32> = BoundedVec::new();
        build_order.try_reserve_exact(n, fuel)?;

        while let Some((lo, hi, depth_mod, parent, is_right)) = stack.pop() {
            if lo >= hi {
                continue;
            }
            fuel.step((hi - lo).max(1))?;

            let mut min_a = ref_attrs[work[lo]];
            let mut max_a = min_a;
            for &loc in &work[lo + 1..hi] {
                let a = ref_attrs[loc];
                for m in 0..ATTR_DIMS {
                    if a[m] < min_a[m] {
                        min_a[m] = a[m];
                    }
                    if a[m] > max_a[m] {
                        max_a[m] = a[m];
                    }
                }
            }

            let mut split_attr: Option<usize> = None;
            let mut best_norm_spread = 0.0f64;
            for m in 0..ATTR_DIMS {
                let spread = max_a[m] - min_a[m];
                if spread > ATTR_EPS[m] {
                    let norm_spread = spread / ATTR_EPS[m];
                    if norm_spread > best_norm_spread {
                        best_norm_spread = norm_spread;
                        split_attr = Some(m);
                    }
                }
            }
            if split_attr.is_none() && depth_mod == 2 {
                for m in 0..ATTR_DIMS {
                    let spread = max_a[m] - min_a[m];
                    if spread > 0.0 {
                        let norm_spread = spread / ATTR_EPS[m];
                        if norm_spread > best_norm_spread {
                            best_norm_spread = norm_spread;
                            split_attr = Some(m);
                        }
                    }
                }
            }

            let mid = lo + (hi - lo) / 2;
            let slice = &mut work[lo..hi];
            let local_mid = mid - lo;
            if let Some(attr_dim) = split_attr {
                weavon_base::sort::select_nth_usize_by(slice, local_mid, &|la, lb| {
                    ref_attrs[la][attr_dim]
                        .total_cmp(&ref_attrs[lb][attr_dim])
                        .then_with(|| ref_indices[la].cmp(&ref_indices[lb]))
                });
            } else {
                let axis = depth_mod & 1;
                weavon_base::sort::select_nth_usize_by(slice, local_mid, &|la, lb| {
                    let pa = reference_atoms[ref_indices[la]].canonical_point();
                    let pb = reference_atoms[ref_indices[lb]].canonical_point();
                    let primary = if axis == 0 {
                        pa.x()
                            .total_cmp(&pb.x())
                            .then_with(|| pa.y().total_cmp(&pb.y()))
                    } else {
                        pa.y()
                            .total_cmp(&pb.y())
                            .then_with(|| pa.x().total_cmp(&pb.x()))
                    };
                    primary.then_with(|| ref_indices[la].cmp(&ref_indices[lb]))
                });
            }

            let loc = work[mid];
            let r_idx = ref_indices[loc];
            let p = reference_atoms[r_idx].canonical_point();
            let order = reference_atoms[r_idx].paint_order();
            let a = ref_attrs[loc];
            let node_id = nodes.len() as u32;
            nodes.push(
                AttrKdNode {
                    ref_idx: r_idx,
                    x: p.x(),
                    y: p.y(),
                    order,
                    min_x: p.x(),
                    max_x: p.x(),
                    min_y: p.y(),
                    max_y: p.y(),
                    min_a: a,
                    max_a: a,
                    alive: true,
                    alive_count: 1,
                    min_alive_order: order,
                    left: NO_NODE,
                    right: NO_NODE,
                    parent,
                },
                fuel,
            )?;
            build_order.push(node_id, fuel)?;
            if parent == NO_NODE {
                root = node_id;
            } else if is_right {
                nodes[parent as usize].right = node_id;
            } else {
                nodes[parent as usize].left = node_id;
            }
            let next_depth = (depth_mod + 1) % 3;
            if mid + 1 < hi {
                stack.push((mid + 1, hi, next_depth, node_id, true), fuel)?;
            }
            if lo < mid {
                stack.push((lo, mid, next_depth, node_id, false), fuel)?;
            }
        }

        for &nid in build_order.iter().rev() {
            let n_idx = nid as usize;
            let left = nodes[n_idx].left;
            let right = nodes[n_idx].right;
            let mut min_x = nodes[n_idx].x;
            let mut max_x = nodes[n_idx].x;
            let mut min_y = nodes[n_idx].y;
            let mut max_y = nodes[n_idx].y;
            let mut min_a = nodes[n_idx].min_a;
            let mut max_a = nodes[n_idx].max_a;
            let mut alive_count = 1u32;
            let mut min_alive_order = nodes[n_idx].order;
            for child in [left, right] {
                if child != NO_NODE {
                    let c = nodes[child as usize];
                    if c.min_x < min_x {
                        min_x = c.min_x;
                    }
                    if c.max_x > max_x {
                        max_x = c.max_x;
                    }
                    if c.min_y < min_y {
                        min_y = c.min_y;
                    }
                    if c.max_y > max_y {
                        max_y = c.max_y;
                    }
                    for m in 0..ATTR_DIMS {
                        if c.min_a[m] < min_a[m] {
                            min_a[m] = c.min_a[m];
                        }
                        if c.max_a[m] > max_a[m] {
                            max_a[m] = c.max_a[m];
                        }
                    }
                    alive_count += c.alive_count;
                    if c.min_alive_order < min_alive_order {
                        min_alive_order = c.min_alive_order;
                    }
                }
            }
            nodes[n_idx].min_x = min_x;
            nodes[n_idx].max_x = max_x;
            nodes[n_idx].min_y = min_y;
            nodes[n_idx].max_y = max_y;
            nodes[n_idx].min_a = min_a;
            nodes[n_idx].max_a = max_a;
            nodes[n_idx].alive_count = alive_count;
            nodes[n_idx].min_alive_order = min_alive_order;
        }

        Ok(Self { nodes, root })
    }

    fn alive_count(&self) -> u32 {
        if self.root == NO_NODE {
            0
        } else {
            self.nodes[self.root as usize].alive_count
        }
    }

    fn ref_index(&self, node_id: u32) -> usize {
        self.nodes[node_id as usize].ref_idx
    }

    fn mark_dead(&mut self, node_id: u32) {
        self.nodes[node_id as usize].alive = false;
        let mut cur = node_id;
        while cur != NO_NODE {
            let idx = cur as usize;
            let mut count = u32::from(self.nodes[idx].alive);
            let mut min_ord = if self.nodes[idx].alive {
                self.nodes[idx].order
            } else {
                u64::MAX
            };
            let left = self.nodes[idx].left;
            if left != NO_NODE {
                let c = self.nodes[left as usize];
                count += c.alive_count;
                if c.alive_count > 0 && c.min_alive_order < min_ord {
                    min_ord = c.min_alive_order;
                }
            }
            let right = self.nodes[idx].right;
            if right != NO_NODE {
                let c = self.nodes[right as usize];
                count += c.alive_count;
                if c.alive_count > 0 && c.min_alive_order < min_ord {
                    min_ord = c.min_alive_order;
                }
            }
            self.nodes[idx].alive_count = count;
            self.nodes[idx].min_alive_order = min_ord;
            cur = self.nodes[idx].parent;
        }
    }

    fn attr_box_compatible(q_attrs: &[f64; ATTR_DIMS], node: &AttrKdNode) -> bool {
        for m in 0..ATTR_DIMS {
            let scale = if (4..8).contains(&m) {
                q_attrs[m].abs().max(DIRECT_SUBTRACTION_LIMIT)
            } else {
                q_attrs[m].abs()
            };
            let eps = ATTR_EPS[m] + 4.0 * f64::EPSILON * scale;
            if q_attrs[m] + eps < node.min_a[m] || q_attrs[m] - eps > node.max_a[m] {
                return false;
            }
        }
        true
    }

    fn nearest_within(
        &self,
        query: &KdQuery,
        ctx: &MatchContext<'_>,
        fuel: &mut Fuel,
    ) -> Result<Option<(u32, PairClassification)>> {
        if self.root == NO_NODE || self.alive_count() == 0 {
            return Ok(None);
        }
        let mut best: Option<(u32, f64, f64, f64, u64, PairClassification)> = None;
        let mut best_d2 = f64::INFINITY;

        let mut stack: BoundedVec<u32> = BoundedVec::new();
        stack.push(self.root, fuel)?;

        while let Some(nid) = stack.pop() {
            fuel.step(1)?;
            let node = self.nodes[nid as usize];
            if node.alive_count == 0 || !Self::attr_box_compatible(&query.q_attrs, &node) {
                continue;
            }
            let bd2 = box_dist2(
                query.qx, query.qy, node.min_x, node.max_x, node.min_y, node.max_y,
            );
            if bd2 > best_d2 {
                continue;
            }
            if let Some((_, _, bx, by, border, _)) = best
                && bd2 == best_d2
                && (node.min_x, node.min_y, node.min_alive_order) >= (bx, by, border)
            {
                continue;
            }

            if node.alive {
                let dx = query.qx - node.x;
                let dy = query.qy - node.y;
                let d2 = dx * dx + dy * dy;
                let better = match best {
                    None => d2 <= best_d2,
                    Some((_, bd, bx, by, border, _)) => {
                        d2 < bd
                            || (d2 == bd
                                && (node
                                    .x
                                    .total_cmp(&bx)
                                    .then_with(|| node.y.total_cmp(&by))
                                    .then_with(|| node.order.cmp(&border))
                                    == Ordering::Less))
                    }
                };
                if better && let Some(cls) = ctx.classify_pair(query.in_idx, node.ref_idx, fuel)? {
                    best = Some((nid, d2, node.x, node.y, node.order, cls));
                    best_d2 = d2;
                }
            }

            let left = node.left;
            let right = node.right;
            match (left != NO_NODE, right != NO_NODE) {
                (true, true) => {
                    let ln = self.nodes[left as usize];
                    let rn = self.nodes[right as usize];
                    let ld = if ln.alive_count > 0 {
                        box_dist2(query.qx, query.qy, ln.min_x, ln.max_x, ln.min_y, ln.max_y)
                    } else {
                        f64::INFINITY
                    };
                    let rd = if rn.alive_count > 0 {
                        box_dist2(query.qx, query.qy, rn.min_x, rn.max_x, rn.min_y, rn.max_y)
                    } else {
                        f64::INFINITY
                    };
                    let left_first =
                        ld < rd || (ld == rd && ln.min_alive_order <= rn.min_alive_order);
                    if left_first {
                        if rn.alive_count > 0 && rd <= best_d2 {
                            stack.push(right, fuel)?;
                        }
                        if ln.alive_count > 0 && ld <= best_d2 {
                            stack.push(left, fuel)?;
                        }
                    } else {
                        if ln.alive_count > 0 && ld <= best_d2 {
                            stack.push(left, fuel)?;
                        }
                        if rn.alive_count > 0 && rd <= best_d2 {
                            stack.push(right, fuel)?;
                        }
                    }
                }
                (true, false) => {
                    if self.nodes[left as usize].alive_count > 0 {
                        stack.push(left, fuel)?;
                    }
                }
                (false, true) => {
                    if self.nodes[right as usize].alive_count > 0 {
                        stack.push(right, fuel)?;
                    }
                }
                (false, false) => {}
            }
        }
        Ok(best.map(|(nid, _, _, _, _, cls)| (nid, cls)))
    }
}
