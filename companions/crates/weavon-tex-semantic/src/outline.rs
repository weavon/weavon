use crate::{
    BudgetError, Error, Fuel, Result, charge,
    tap::{Converged, MathNode, Record, Role},
};
use std::collections::{BTreeMap, BTreeSet};

const MAX_NESTING: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Form {
    /// Part of a line of text, for example an `\mbox`.
    Inline,
    Block,
    /// Paragraph text around a block, for example a displayed equation.
    Split,
}

pub(crate) struct Group {
    pub id: u64,
    pub role: Role,
    pub form: Form,
    pub children: Vec<usize>,
    /// The number of children that belong to the heading of a section.
    pub heading: usize,
    pub captions: usize,
    /// The caption that can be the `caption` or the `figcaption` of this group.
    /// HTML permits one, as the first or the last child. A `caption` holds no
    /// other table.
    pub figcaption: Option<usize>,
    /// The children share lines of text.
    running: bool,
}

impl Group {
    /// The group leaves the text around it. A note goes after its paragraph.
    pub fn lifted(&self) -> bool {
        matches!(self.role, Role::Footnote | Role::Float)
    }
}

pub(crate) enum Node<'a> {
    Word(u64, &'a str),
    Formula(u64, &'a MathNode),
    Group(Group),
}

/// The live groups and tokens of one run. A child always follows its parent.
pub(crate) struct Outline<'a> {
    pub nodes: Vec<Node<'a>>,
    pub parents: Vec<usize>,
    pub roles: BTreeMap<u64, Role>,
    pub discarded: BTreeSet<u64>,
}

fn permits(parent: Option<Role>, role: Role) -> bool {
    use Role::*;
    match (parent, role) {
        (None, Document) => true,
        (None, _) | (_, Document) | (_, Section(0 | 7..)) | (_, Columns(0)) => false,
        (Some(List | OrderedList), r) => r == ListItem,
        (Some(Bibliography), r) => r == BibItem,
        (Some(Table), r) => matches!(r, TableHeader | TableBody | Caption),
        (Some(TableHeader | TableBody), r) => r == TableRow,
        (Some(TableRow), r) => r == TableCell,
        (Some(Figure | Float | Box), Caption) => true,
        (_, ListItem | BibItem | TableHeader | TableBody | TableRow | TableCell | Caption) => false,
        (Some(Paragraph), Paragraph) => false,
        (Some(Paragraph | Author), r) => !is_division(r),
        (Some(Section(a)), Section(b)) => b > a,
        _ => true,
    }
}

fn is_division(role: Role) -> bool {
    use Role::*;
    matches!(
        role,
        Section(_) | Title | Author | Abstract | Bibliography | Document
    )
}

fn holds_text(role: Role) -> bool {
    use Role::*;
    !matches!(
        role,
        List | OrderedList | Table | TableHeader | TableBody | TableRow | Bibliography
    )
}

impl<'a> Outline<'a> {
    pub fn new(run: &'a Converged, f: &mut Fuel) -> Result<Self> {
        charge(f, run.records.len(), 1024)?;
        let mut doc = Self {
            nodes: Vec::new(),
            parents: Vec::new(),
            roles: BTreeMap::new(),
            discarded: run.discarded.clone(),
        };
        let mut stack: Vec<usize> = Vec::new();
        let mut narrow = Vec::new();
        let mut dropped = 0usize;
        for r in &run.records {
            f.step(128)?;
            let id = match r {
                Record::Close if dropped > 0 => {
                    dropped -= 1;
                    continue;
                }
                Record::Close => {
                    stack.pop().ok_or(Error::UnbalancedGroup)?;
                    narrow.pop();
                    continue;
                }
                Record::Open(id, ..)
                | Record::Word(id, ..)
                | Record::Formula(id, ..)
                | Record::Unknown(id, _) => *id,
                _ => continue,
            };
            if dropped > 0 || run.discarded.contains(&id) {
                doc.discarded.insert(id);
                dropped += usize::from(matches!(r, Record::Open(..)));
                continue;
            }
            let parent = stack.last().copied();
            let around = parent.and_then(|i| doc.group(i)).map(|g| g.role);
            let node = match r {
                Record::Open(_, role, _) => {
                    let inside = narrow.last() == Some(&true);
                    if !permits(around, *role)
                        || inside && (is_division(*role) || *role == Role::Float)
                        || parent.is_none() && !doc.nodes.is_empty()
                    {
                        return Err(Error::InvalidStructure);
                    }
                    if stack.len() >= MAX_NESTING {
                        return Err(BudgetError::DepthExceeded.into());
                    }
                    narrow.push(
                        inside
                            || matches!(
                                role,
                                Role::TableCell | Role::Caption | Role::Title | Role::Equation
                            ),
                    );
                    stack.push(doc.nodes.len());
                    doc.roles.insert(id, *role);
                    Node::Group(Group {
                        id,
                        role: *role,
                        form: Form::Block,
                        children: Vec::new(),
                        heading: 0,
                        captions: 0,
                        figcaption: None,
                        running: false,
                    })
                }
                Record::Unknown(_, e) => {
                    if let Error::Unresolved { source, reason, .. } = e {
                        charge(f, source.len().saturating_add(reason.len()), 1)?;
                    }
                    return Err(e.clone());
                }
                _ if !around.is_some_and(holds_text) => return Err(Error::InvalidStructure),
                Record::Word(_, s, _) => Node::Word(id, s),
                Record::Formula(_, tree, ..) => Node::Formula(id, tree),
                _ => continue,
            };
            let at = doc.nodes.len();
            if let Some(Node::Group(g)) = parent.and_then(|i| doc.nodes.get_mut(i)) {
                g.children.push(at);
            }
            doc.nodes.push(node);
            doc.parents.push(parent.unwrap_or(0));
        }
        if doc.nodes.is_empty() {
            return Err(Error::InvalidStructure);
        }
        doc.arrange(f)?;
        Ok(doc)
    }

    pub fn group(&self, at: usize) -> Option<&Group> {
        match self.nodes.get(at) {
            Some(Node::Group(g)) => Some(g),
            _ => None,
        }
    }

    /// Finds the groups that are part of a line of text, from their content and
    /// from the text around them.
    fn arrange(&mut self, f: &mut Fuel) -> Result<()> {
        f.step(self.nodes.len().saturating_mul(16))?;
        let is = |doc: &Self, at: usize, roles: &[Role]| {
            doc.group(at).is_some_and(|g| roles.contains(&g.role))
        };
        let mut phrasing = vec![true; self.nodes.len()];
        let mut tabular = vec![false; self.nodes.len()];
        for at in (0..self.nodes.len()).rev() {
            let Some(g) = self.group(at) else {
                continue;
            };
            let whole = g.children.iter().all(|&c| phrasing[c]);
            let captions = g
                .children
                .iter()
                .filter(|&&c| is(self, c, &[Role::Caption]));
            let captions = captions.count();
            if captions > 1 && matches!(g.role, Role::Figure | Role::Table)
                || g.role == Role::Title && !whole
            {
                return Err(Error::InvalidStructure);
            }
            phrasing[at] = g.lifted() || matches!(g.role, Role::Box | Role::Figure) && whole;
            let mut placed = g
                .children
                .iter()
                .copied()
                .filter(|&c| !self.group(c).is_some_and(Group::lifted));
            let first = placed.clone().next().filter(|_| g.role != Role::Figure);
            let figcaption = [first, placed.next_back()]
                .into_iter()
                .flatten()
                .find(|&c| captions == 1 && is(self, c, &[Role::Caption]));
            if g.role == Role::Table
                && captions == 1
                && figcaption.is_none_or(|caption| tabular[caption])
            {
                return Err(Error::InvalidStructure);
            }
            tabular[at] = g.role == Role::Table || g.children.iter().any(|&c| tabular[c]);
            if let Some(Node::Group(g)) = self.nodes.get_mut(at) {
                g.captions = captions;
                g.figcaption = figcaption;
            }
        }
        for at in 0..self.nodes.len() {
            let Some(g) = self.group(at) else {
                continue;
            };
            let running = at > 0
                && self.group(self.parents[at]).is_some_and(|above| {
                    above.running
                        && (!matches!(above.role, Role::Section(_))
                            || above.children[..above.heading].last() >= Some(&at))
                });
            let form = match g.role {
                Role::Box | Role::Figure if running && phrasing[at] => Form::Inline,
                Role::Paragraph | Role::Author if !g.children.iter().all(|&c| phrasing[c]) => {
                    Form::Split
                }
                _ => Form::Block,
            };
            let in_heading =
                |&&c: &&usize| phrasing[c] && !is(self, c, &[Role::Float, Role::Figure]);
            let (heading, running) = match g.role {
                Role::Section(_) => {
                    let n = g.children.iter().take_while(in_heading).count();
                    (n, n > 0)
                }
                Role::Box | Role::Figure => {
                    let has_token = g.children.iter().any(|&c| self.group(c).is_none());
                    (0, form == Form::Inline || has_token)
                }
                Role::Document | Role::Columns(_) | Role::Abstract | Role::Float => (0, false),
                role => (0, holds_text(role)),
            };
            if let Some(Node::Group(g)) = self.nodes.get_mut(at) {
                g.form = form;
                g.heading = heading;
                g.running = running;
            }
        }
        Ok(())
    }

    /// The groups that end the heading of the section around them.
    pub fn heading_ends(&self) -> BTreeSet<u64> {
        let sections = self.nodes.iter().filter_map(|n| match n {
            Node::Group(g) if matches!(g.role, Role::Section(_)) => g.children.get(g.heading),
            _ => None,
        });
        sections
            .filter_map(|&c| self.group(c).map(|g| g.id))
            .collect()
    }
}
