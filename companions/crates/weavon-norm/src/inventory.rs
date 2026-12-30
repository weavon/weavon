use crate::consolidate::{Line, origins, rows, trimmed};
use crate::*;
use std::ops::Range;
use weavon_current_engine::{Operation, Step};
use weavon_resolve::{AnalysisId, NonEmptyText, Revision, Selection, Sha256Digest};

#[derive(Debug, PartialEq, Eq)]
pub struct Source {
    pub id: String,
    pub name: String,
    pub digest: Digest32,
    pub role: &'static str,
    pub date: Option<Date>,
    pub text: String,
}

#[derive(Debug, PartialEq)]
pub struct Anchor {
    pub source: usize,
    pub selection: Selection,
    pub legal_block: usize,
    pub address: String,
    pub bytes: Range<usize>,
    pub origin: Range<usize>,
    pub digest: Digest32,
    pub edits: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Diagnostic {
    UndefinedTerm(String),
    AmbiguousShadow(String),
    OutOfScope(String),
    MissingReference(String),
    DanglingOverride(String),
    PriorityCycle,
    InvalidExpression,
    UnknownVariable(String),
    AmbiguousName(String),
    UnreadableValue(String),
    UnreadLink(String),
    HeadingOverride(String),
    Uncertain(String),
    DayNumber,
    Uninstructed,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Definition {
    pub term: String,
    pub value: Option<String>,
    pub shadows: Option<usize>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Reference {
    pub text: String,
    pub target: std::result::Result<usize, &'static str>,
}

#[derive(Debug, PartialEq)]
pub struct Clause {
    pub id: String,
    pub anchor: Anchor,
    pub scope: Vec<String>,
    pub status: Status,
    pub definition: Option<Definition>,
    pub references: Vec<Reference>,
    pub cross_reference: Option<String>,
    pub overrides: Option<String>,
    pub guards: Vec<Guard>,
    pub atoms: Vec<Atom>,
    pub unread: Option<String>,
    pub diagnostics: Vec<Diagnostic>,
    pub(crate) body: String,
    pub(crate) label: Option<String>,
    pub(crate) amendment: bool,
    pub(crate) doubt: Option<usize>,
}

#[derive(Debug)]
pub struct Inventory {
    pub sources: Vec<Source>,
    pub document: Document,
    pub consolidated_digest: Digest32,
    pub edits: Vec<Resolution>,
    pub clauses: Vec<Clause>,
    pub coverage: Coverage,
    pub effective_floor: Option<Date>,
    pub(crate) population: BTreeSet<String>,
}

impl PartialEq for Inventory {
    fn eq(&self, other: &Self) -> bool {
        self.document.source() == other.document.source()
            && self.document.digest() == other.document.digest()
            && self.sources == other.sources
            && self.consolidated_digest == other.consolidated_digest
            && self.edits == other.edits
            && self.clauses == other.clauses
            && self.coverage == other.coverage
            && self.effective_floor == other.effective_floor
            && self.population == other.population
    }
}

impl Inventory {
    pub fn text(&self, anchor: &Anchor) -> Option<&str> {
        let text = if anchor.source == 0 {
            self.document.text()
        } else {
            &self.sources.get(anchor.source)?.text
        };
        text.get(anchor.bytes.clone())
    }
}

pub(crate) const LABELS: [&str; 15] = [
    "amendment",
    "annex",
    "appendix",
    "article",
    "attachment",
    "chapter",
    "division",
    "exhibit",
    "part",
    "schedule",
    "section",
    "subchapter",
    "subpart",
    "title",
    "§",
];

const RULE_WORDS: &str = " agree agrees all any are assigns be been can cannot could covenants \
    delivers each every except forfeits grants guarantees had has have if indemnifies is may must \
    never no not notwithstanding only overrides owe owes pays promises represents see shall \
    should terminates unless waive waives warrants was were when will would ";

const JOINING_WORDS: &str = " a an and as at by for from in into of on or per the to under upon \
    via with without ";

const DRAFTING_WORDS: &str = " a added adding after agreement all amended amending amendment and \
    annex appear appearing appears appendix are article as at attached attachment be become \
    becomes before by change changed clause contained contract delete deleted deleting each end \
    entirety every exhibit existing first follow following follows for forth from further \
    heading hereby hereto immediately in insert inserted inserting into introductory is it its \
    lieu new no number of on original paragraph paragraphs part phrase place places read reads \
    redesignate redesignated remove removed removing renumbered replace replaced replacing \
    reserved respectively restated revise revised schedule section sections sentence set shall \
    strike stricken striking subparagraph subsection substituted substituting such text that the \
    thereof therein this title to where wherever which with word words ";

fn listed(list: &str, word: &str) -> bool {
    list.split_whitespace()
        .any(|entry| entry.eq_ignore_ascii_case(word))
}

pub(crate) fn numbering(s: &str) -> bool {
    let group = |s: &str| {
        let digits = s.bytes().take_while(u8::is_ascii_digit).count();
        let letters = &s.as_bytes()[digits..];
        match (digits, letters) {
            (1..=6, []) => true,
            (1..=6, [one]) => one.is_ascii_alphabetic(),
            (0, [first, rest @ ..]) if first.is_ascii_alphabetic() => {
                (rest.len() < 4 && rest.iter().all(|b| b == first))
                    || (rest.len() < 8 && letters.iter().all(|b| b"ivxlcdmIVXLCDM".contains(b)))
            }
            _ => false,
        }
    };
    let s = s.strip_suffix(['.', ':']).unwrap_or(s);
    s.len() <= 32 && s.split(['.', '-']).all(group)
}

fn labelled(s: &str) -> Option<&str> {
    let (word, rest) = s.split_once(char::is_whitespace).unwrap_or((s, ""));
    if LABELS.contains(&word.to_lowercase().as_str()) {
        let rest = rest.trim_start();
        let end = rest.find(|c: char| c.is_whitespace() || ":–—".contains(c));
        let (number, title) = rest.split_at(end.unwrap_or(rest.len()));
        let title = title.trim_start_matches(|c: char| c.is_whitespace() || ":–—".contains(c));
        return numbering(number).then_some(title);
    }
    let inner = word.strip_prefix('(').and_then(|s| s.strip_suffix(')'));
    let marked = word.ends_with(['.', ':']) || word.contains(char::is_numeric);
    let known = inner.is_some_and(numbering) || (marked && numbering(word));
    known.then(|| rest.trim_start())
}

fn title(s: &str) -> bool {
    let s = labelled(s).map_or(s, |title| title.strip_suffix('.').unwrap_or(title));
    let cased = |c: char| c.is_uppercase() || c.is_lowercase();
    let known = |c: char| cased(c) || c.is_whitespace() || ",-–—'’&/:".contains(c);
    let words: Vec<_> = s.split(|c| !cased(c)).filter(|w| !w.is_empty()).collect();
    let capital = |w: &&str| w.starts_with(char::is_uppercase) || listed(JOINING_WORDS, w);
    s.chars().all(known)
        && !words.iter().any(|w| listed(RULE_WORDS, w))
        && (words.len() <= 2 || words.iter().all(capital))
}

fn heading(s: &str) -> Option<(usize, &str)> {
    let hashes = s.bytes().take_while(|b| *b == b'#').count();
    if (1..=6).contains(&hashes) && s[hashes..].starts_with(' ') {
        return Some((hashes, s[hashes..].trim()));
    }
    let (kind, number) = s.split_once(' ')?;
    let level = match kind {
        "Article" | "ARTICLE" | "Exhibit" | "EXHIBIT" => 1,
        "Section" | "SECTION" | "§" => 2,
        _ => return None,
    };
    numbering(number).then_some((level, s))
}

fn identity(s: &str) -> (Option<&str>, &str) {
    let s = match s.split_once(' ') {
        Some((prefix, tail))
            if prefix.ends_with('.')
                && prefix.starts_with(|c: char| c.is_ascii_digit())
                && prefix.bytes().all(|b| b.is_ascii_digit() || b == b'.') =>
        {
            tail.trim_start()
        }
        _ => s,
    };
    if let Some((id, body)) = s
        .strip_prefix('[')
        .and_then(|s| s.split_once(']'))
        .or_else(|| s.split_once(':'))
        && let Some(suffix) = id.strip_prefix("cl_")
        && slug(suffix, 60)
    {
        return (Some(id), body.trim());
    }
    (None, s)
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
}

fn drafting(clause: &str, places: &BTreeSet<String>) -> bool {
    let mut rest = clause;
    let mut plain = String::new();
    while let Some(at) = rest.find(['"', '“', '”']) {
        plain.push_str(&rest[..at]);
        let inside = rest[at..].trim_start_matches(['"', '“']);
        let Some((_, after)) = inside.split_once(['"', '”']) else {
            return false;
        };
        plain.push(' ');
        rest = after;
    }
    plain.push_str(rest);
    words(&plain).all(|word| places.contains(word) || listed(DRAFTING_WORDS, word))
}

fn instructed(amendment: &Amendment, f: &mut Fuel) -> Result<Vec<bool>> {
    let text = amendment.document.text();
    charge(f, sum(text.len(), 1)?, 48, 4)?;
    let mut joined = String::with_capacity(text.len());
    let mut starts = Vec::new();
    for word in text.split_whitespace() {
        starts.push(joined.len());
        joined.push_str(word);
        joined.push(' ');
    }
    let mut read = vec![false; starts.len()];
    let mut places: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    for i in &amendment.instructions {
        let (first, second) = match &i.operation {
            Operation::RedesignateParagraph { from, to } => (from, Some(to)),
            Operation::ReviseParagraph { target, .. }
            | Operation::AddParagraph { target, .. }
            | Operation::RemoveParagraph { target, .. }
            | Operation::ReplaceExhibitOrSchedule { target, .. }
            | Operation::ReplaceQuotedSpan { within: target, .. } => (target, None),
        };
        let named = places.entry(i.clause.as_str()).or_default();
        let number = amendment.number.map(|number| number.to_string());
        let ends = [Some(first), second].into_iter().flatten();
        for place in ends.map(ToString::to_string).chain(number) {
            charge(f, sum(place.len(), 1)?, 64, 16)?;
            named.extend(words(&place).map(str::to_owned));
        }
    }
    for i in &amendment.instructions {
        let content = match &i.operation {
            Operation::ReviseParagraph { content, .. }
            | Operation::AddParagraph { content, .. }
            | Operation::ReplaceExhibitOrSchedule { content, .. } => content.as_str(),
            _ => "",
        };
        charge(f, sum(i.clause.len(), content.len())?, 8, 48)?;
        let clause = if drafting(&i.clause, &places[i.clause.as_str()]) {
            i.clause.as_str()
        } else {
            ""
        };
        for part in [clause, content] {
            f.step(joined.len())?;
            let part = part.split_whitespace().collect::<Vec<_>>().join(" ");
            let Some(from) = joined.find(&part).filter(|_| !part.is_empty()) else {
                continue;
            };
            let to = from + part.len();
            let first = starts.partition_point(|start| *start <= from) - 1;
            for (at, start) in starts.iter().enumerate().skip(first) {
                if *start >= to {
                    break;
                }
                let end = starts.get(at + 1).map_or(joined.len(), |next| *next) - 1;
                let left = &joined[*start..from.max(*start)];
                let right = &joined[to.min(end)..end];
                read[at] |=
                    !left.contains(char::is_alphanumeric) && !right.contains(char::is_alphanumeric);
            }
        }
    }
    Ok(read)
}

pub(crate) fn segment(
    doc: &Document,
    source: usize,
    digest: Digest32,
    lines: Vec<Line>,
    mut instructed: Option<std::vec::IntoIter<bool>>,
    f: &mut Fuel,
) -> Result<Vec<Clause>> {
    let name = doc.source().as_str();
    let checked = |s: &str| NonEmptyText::new(s).map_err(|_| Error::InvalidSource);
    let revision = Revision {
        source_id: checked(name)?,
        digest: Sha256Digest::from_bytes(digest.into_bytes()),
        analysis: AnalysisId {
            segmentation_version: checked("norm-lines-2")?,
            fingerprint: Some(Sha256Digest::from_bytes(
                Sha256::digest(
                    format!(
                        "{}:NFC:trim:casefold:{UNICODE_VERSION}:scope-v2",
                        weavon_current_engine::SEGMENTATION_VERSION
                    )
                    .as_bytes(),
                )
                .into_bytes(),
            )),
        },
    };
    let mut out = Vec::new();
    let mut lines = lines.into_iter();
    let mut scope: Vec<(usize, String)> = Vec::new();
    let mut opened = None;
    let mut nodes = doc.nodes().iter().peekable();
    let mut parents: Vec<&weavon_current_engine::Node> = Vec::new();
    for row in rows(doc.text()) {
        let bytes = trimmed(doc.text(), &row);
        if bytes.is_empty() {
            continue;
        }
        let s = &doc.text()[bytes.clone()];
        let start = bytes.start;
        let i = out.len();
        charge(f, 1, 4096, 48)?;
        charge(f, sum(name.len(), s.len())?, 12, 8)?;
        while let Some(next) = nodes.next_if(|node| node.span().start <= start) {
            while parents
                .last()
                .is_some_and(|p| p.span().end <= next.span().start)
            {
                parents.pop();
            }
            parents.push(next);
        }
        while parents.last().is_some_and(|node| node.span().end <= start) {
            parents.pop();
        }
        let node = parents
            .last()
            .copied()
            .or_else(|| doc.nodes().first())
            .ok_or(Error::Provenance)?;
        let address = node.address().to_string();
        charge(f, address.len(), 8, 4)?;
        let opened_here = node.span().start == start;
        let digest = Sha256::digest(s.as_bytes());
        let locator = format!("{name}#b{}", sum(i, 1)?)
            .parse()
            .map_err(|_| Error::InvalidSource)?;
        let selection = Selection::new(locator, revision.clone())
            .map_err(|_| Error::InvalidSource)?
            .with_expected_digest(Sha256Digest::from_bytes(digest.into_bytes()));
        let Line { origin, edits } = lines.next().ok_or(Error::Provenance)?;
        let anchor = Anchor {
            source,
            selection,
            legal_block: node.block(),
            address,
            bytes,
            origin,
            digest,
            edits,
        };
        let opens = heading(s);
        if let Some((level, _)) = opens {
            while scope.last().is_some_and(|(prev, _)| *prev >= level) {
                scope.pop();
            }
            scope.push((level, format!("doc{source}.s{i}")));
            opened = Some(start);
        }
        let mut path: Vec<_> = scope.iter().map(|(_, s)| s.clone()).collect();
        for ancestor in &parents {
            f.step(1)?;
            let numbered = matches!(
                ancestor.address().steps().last(),
                Some(Step::Part(_) | Step::Section(_))
            );
            if numbered && opened.is_none_or(|from| ancestor.span().start > from) {
                charge(f, 1, 128, 2)?;
                path.push(format!("doc{source}.b{}", ancestor.block()));
            }
        }
        let text = opens.map_or(s, |(_, title)| title);
        f.step(product(if opens.is_some() { 32 } else { 0 }, text.len())?)?;
        let mut status = Status::Outside(Reason::UnsupportedLogic);
        if opens.is_some() && title(text) {
            status = Status::Structural;
        }
        let mut diagnostics = Vec::new();
        let (mut id, mut body) = identity(text);
        if let Some(read) = &mut instructed {
            (id, body) = (None, text);
            let words = s.split_whitespace().zip(read);
            let unread = words.filter(|(word, read)| !read && word.contains(char::is_alphanumeric));
            if unread.count() == 0 {
                status = Status::Structural;
            } else if status != Status::Structural {
                diagnostics.push(Diagnostic::Uninstructed);
            }
        }
        out.push(Clause {
            id: id.unwrap_or_default().to_owned(),
            anchor,
            scope: path,
            status,
            definition: None,
            references: Vec::new(),
            cross_reference: None,
            overrides: None,
            guards: Vec::new(),
            atoms: Vec::new(),
            unread: None,
            diagnostics,
            body: body.to_owned(),
            label: mention::label(text, opens.is_some() || opened_here),
            amendment: instructed.is_some(),
            doubt: None,
        });
    }
    if lines.next().is_some() {
        return Err(Error::Provenance);
    }
    Ok(out)
}

fn name(clauses: &mut [Clause], f: &mut Fuel) -> Result<BTreeMap<String, usize>> {
    let mut ids = BTreeMap::new();
    for (i, clause) in clauses.iter().enumerate() {
        charge(f, 1, 756, 64)?;
        if !clause.id.is_empty() && ids.insert(clause.id.clone(), i).is_some() {
            return Err(Error::DuplicateClause(clause.id.clone()));
        }
    }
    let mut last = 0;
    let mut line = 0;
    for (i, clause) in clauses.iter_mut().enumerate() {
        line = if clause.anchor.source == last {
            line
        } else {
            0
        } + 1;
        last = clause.anchor.source;
        if !clause.id.is_empty() {
            continue;
        }
        let plain = format!("cl_doc{last}_line{line}");
        let mut id = plain.clone();
        for n in 1.. {
            f.step(1)?;
            if !ids.contains_key(&id) {
                break;
            }
            id = format!("{plain}_{n}");
        }
        ids.insert(id.clone(), i);
        clause.id = id;
    }
    Ok(ids)
}

pub(crate) fn build(
    room: &Room,
    sources: Vec<Source>,
    document: Document,
    edits: Vec<Resolution>,
    lines: Vec<Line>,
    floor: Option<Date>,
    f: &mut Fuel,
) -> Result<Inventory> {
    charge(f, document.text().len(), 4, 2)?;
    let consolidated_digest = if edits.is_empty() {
        sources[0].digest
    } else {
        Sha256::digest(document.text().as_bytes())
    };
    let mut clauses = segment(&document, 0, consolidated_digest, lines, None, f)?;
    for clause in &clauses {
        let a = &clause.anchor;
        f.step(sum(a.bytes.len(), 1)?)?;
        let base = sources[0].text.get(a.origin.clone());
        if a.edits.is_empty() && base != document.text().get(a.bytes.clone()) {
            return Err(Error::Provenance);
        }
    }
    let exhibits = room.exhibits.iter().map(|doc| (doc, None));
    let amendments = room.amendments.iter().map(|a| (&a.document, Some(a)));
    for (i, (doc, amendment)) in exhibits.chain(amendments).enumerate() {
        let read = amendment.map(|a| instructed(a, f)).transpose()?;
        let lines = origins(doc.text(), f)?;
        let digest = sources[i + 1].digest;
        let read = read.map(Vec::into_iter);
        clauses.extend(segment(doc, i + 1, digest, lines, read, f)?);
    }
    let ids = name(&mut clauses, f)?;
    let mut population = BTreeSet::new();
    for clause in &clauses {
        if clause.status != Status::Structural {
            population.insert(clause.id.clone());
        }
    }
    scope::resolve(&mut clauses, &ids, &room.variables, f)?;
    let mut coverage = Coverage::default();
    for clause in &clauses {
        coverage.record(clause.status);
    }
    if coverage.total != population.len() {
        return Err(Error::Provenance);
    }
    Ok(Inventory {
        sources,
        document,
        edits,
        consolidated_digest,
        clauses,
        coverage,
        population,
        effective_floor: floor,
    })
}
