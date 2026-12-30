use super::*;
use weavon_archive::gather::Gather as _;

pub(super) fn collect_internal_targets(
    nodes: &[Node],
    explicit: &mut Vec<(usize, Option<f64>)>,
    named: &mut HashSet<String>,
) {
    for node in nodes {
        match node {
            Node::Annot(Some(AnnotTarget::Explicit { page, y })) => explicit.push((*page, *y)),
            Node::Annot(Some(AnnotTarget::Named(name))) => {
                named.insert(name.strip_prefix('#').unwrap_or(name).to_owned());
            }
            Node::Elem(elem) => collect_internal_targets(&elem.kids, explicit, named),
            _ => {}
        }
    }
}

pub(super) fn peek_node_runs<'r>(
    nodes: &[Node],
    runs: &[((usize, i64), Vec<&'r TextRun>)],
    out: &mut Vec<(usize, &'r TextRun)>,
) {
    for node in nodes {
        match node {
            Node::Content { page, mcid } => {
                if let Ok(i) = runs.binary_search_by_key(&(*page, *mcid), |&(k, _)| k) {
                    for run in &runs[i].1 {
                        out.push((*page, *run));
                    }
                }
            }
            Node::Elem(elem) if elem.tag != "Artifact" => peek_node_runs(&elem.kids, runs, out),
            _ => {}
        }
    }
}

pub(super) fn slugify_heading(text: &str, used: &mut HashSet<String>) -> String {
    let mut base = String::new();
    let mut prev_dash = false;
    for c in text.chars() {
        if c.is_alphanumeric() {
            for lc in c.to_lowercase() {
                base.push(lc);
            }
            prev_dash = false;
        } else if (c.is_whitespace() || c == '-' || c == '_') && !base.is_empty() && !prev_dash {
            base.push('-');
            prev_dash = true;
        }
    }
    while base.ends_with('-') {
        base.pop();
    }
    if base.is_empty() {
        base = "section".to_owned();
    }
    if used.insert(base.clone()) {
        return base;
    }
    let mut suffix = 1usize;
    loop {
        let candidate = weavon_ast::join_text!(base, "-", suffix);
        if used.insert(candidate.clone()) {
            return candidate;
        }
        suffix += 1;
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum AnchorKind {
    Heading,
    Note,
}

/// The identifiers of the headings or of the notes.
#[derive(Default)]
pub(super) struct Anchors {
    /// The address of each element with its identifier.
    pub(super) ids: Vec<(usize, String)>,
    /// The page and the height of each identifier.
    pub(super) places: Vec<(usize, f64, String)>,
}

impl Anchors {
    pub(super) fn id_of(&self, elem: &Elem) -> Option<&str> {
        let key = std::ptr::from_ref(elem) as usize;
        let i = self.ids.binary_search_by_key(&key, |&(k, _)| k).ok()?;
        self.ids.get(i).map(|(_, id)| id.as_str())
    }
}

pub(super) struct AnchorSearch<'a> {
    pub(super) runs: &'a [((usize, i64), Vec<&'a TextRun>)],
    pub(super) named_dests: &'a [(String, usize, Option<f64>)],
    pub(super) explicit_dests: &'a [(usize, Option<f64>)],
    pub(super) named_links: &'a HashSet<String>,
    pub(super) used_slugs: HashSet<String>,
    pub(super) claimed_named: HashSet<String>,
    pub(super) note_count: usize,
}

impl AnchorSearch<'_> {
    pub(super) fn collect(&mut self, kind: AnchorKind, nodes: &[Node], out: &mut Anchors) {
        for node in nodes {
            let Node::Elem(elem) = node else { continue };
            let is_anchor = match kind {
                AnchorKind::Heading => heading_level(elem.tag).is_some(),
                AnchorKind::Note => matches!(elem.tag, "Note" | "FENote"),
            };
            if !is_anchor {
                self.collect(kind, &elem.kids, out);
                continue;
            }
            let mut found = Vec::new();
            peek_node_runs(&elem.kids, self.runs, &mut found);
            if let Some(&(page, first)) = found.first()
                && let Some(id) = self.id_at(kind, page, first.y, &found)
            {
                out.ids
                    .push((std::ptr::from_ref(elem) as usize, id.clone()));
                out.places.push((page, first.y, id));
            }
        }
    }

    /// The identifier of an element at `y`, if a link leads to it. A named
    /// destination near `y` comes first.
    fn id_at(
        &mut self,
        kind: AnchorKind,
        page: usize,
        y: f64,
        found: &[(usize, &TextRun)],
    ) -> Option<String> {
        let reach = match kind {
            AnchorKind::Heading => 30.0,
            AnchorKind::Note => 36.0,
        };
        let distance = |at: Option<f64>| at.map_or(reach / 2.0, |at| (at - y).abs());
        let is_near = |on: usize, at: Option<f64>| on == page && distance(at) <= reach;
        let mut named: Option<&str> = None;
        let mut least = f64::INFINITY;
        for (name, on, at) in self.named_dests {
            if is_near(*on, *at) && !self.claimed_named.contains(name) && distance(*at) < least {
                (named, least) = (Some(name.as_str()), distance(*at));
            }
        }
        let is_target = self.explicit_dests.iter().any(|&(on, at)| is_near(on, at));
        if let Some(name) = named
            && (is_target || self.named_links.contains(name))
        {
            self.claimed_named.insert(name.to_owned());
            return Some(name.to_owned());
        }
        if !is_target {
            return None;
        }
        if kind == AnchorKind::Heading {
            let words: Vec<&str> = found.iter().map(|(_, run)| run.text.as_str()).gather();
            return Some(slugify_heading(&words.join(" "), &mut self.used_slugs));
        }
        loop {
            self.note_count += 1;
            let candidate = weavon_ast::join_text!("fn", self.note_count);
            if self.used_slugs.insert(candidate.clone()) {
                return Some(candidate);
            }
        }
    }
}
