use super::{Error, Result};
use std::collections::{BTreeMap, BTreeSet};
use weavon_base::json::{JsonKind, JsonRef, JsonValue};
use weavon_living::{
    self as live, Authority, Decision, Derivations, Digest32, Direction, Edge, Formats, Fuel, Host,
    Inventory, Kind, Native, Node, Nodes, Projection, Rule, SignTest, Site, Tie, Value,
};

/// The managed file that states the direction of each formula without a claim.
pub(crate) const DIRECTIONS: &str = "press-directions.tex";
const WATCH: &str = "direction:";

pub(crate) fn string(v: JsonRef<'_>) -> Result<&str> {
    match v.kind() {
        JsonKind::String(s) if !s.is_empty() => Ok(s),
        _ => Err(Error::Invalid),
    }
}
pub(crate) fn number<T: std::str::FromStr>(v: JsonRef<'_>) -> Result<T> {
    match v.kind() {
        JsonKind::Number(s) => s.parse().map_err(|_| Error::Invalid),
        _ => Err(Error::Invalid),
    }
}
pub(crate) fn field<'a>(v: JsonRef<'a>, name: &str) -> Result<JsonRef<'a>> {
    v.get(name).ok_or(Error::Invalid)
}

/// The bytes of [`DIRECTIONS`]. Each formula has a line with its name and a
/// line with its statement. An edit changes only the statement, because the
/// resolver refuses text that reads like a signature and a name can be any word.
pub(crate) fn directions(formulas: &[(&str, String)]) -> String {
    let mut out = String::from("Directions of the linked formulas\n");
    for (name, statement) in formulas {
        out.push_str(&format!("{name}\n{statement}\n"));
    }
    out
}

/// Render a PDF and check its contents against the source document.
pub trait PdfExportPort {
    fn render_pdf(
        &mut self,
        projection: live::Projection<'_>,
        f: &mut Fuel,
    ) -> live::Result<Vec<u8>>;
    fn verify_pdf(
        &mut self,
        source: &str,
        output: &str,
        snapshot: &live::Snapshot,
        f: &mut Fuel,
    ) -> live::Result<()>;
}

/// Render a single page of plain TeX text.
#[derive(Default)]
pub struct LegacyTexPdfExport;

impl PdfExportPort for LegacyTexPdfExport {
    fn render_pdf(&mut self, p: live::Projection<'_>, f: &mut Fuel) -> live::Result<Vec<u8>> {
        let tex = format!(
            "{}.tex",
            p.file.strip_suffix(".pdf").ok_or(live::Error::Invalid)?
        );
        let source = p.sources.get(&tex).ok_or(live::Error::MissingEvidence)?;
        f.step(source.len())?;
        f.reserve(16384)?;
        Ok(sheet(&article(source)?))
    }

    fn verify_pdf(
        &mut self,
        source: &str,
        output: &str,
        s: &live::Snapshot,
        f: &mut Fuel,
    ) -> live::Result<()> {
        let tex = s.bytes(source)?;
        let pdf = s.bytes(output)?;
        f.step(tex.len() + pdf.len())?;
        if pdf.len() > 8192 {
            return Err(live::Error::Readback);
        }
        f.reserve(16384)?;
        let lines = article(tex)?;
        let figure = weavon_unplot::parse_pdf(pdf).map_err(|_| live::Error::Readback)?;
        if !figure
            .text
            .iter()
            .map(|t| t.text.as_str())
            .eq(lines.iter().copied())
            || pdf != sheet(&lines)
        {
            return Err(live::Error::Readback);
        }
        Ok(())
    }
}

/// Reject extracted PDF text that includes speaker notes or hidden slide text.
pub fn verify_no_pptx_note_leaks(
    pptx_bytes: &[u8],
    pdf_bytes: &[u8],
    f: &mut Fuel,
) -> live::Result<()> {
    let private = live::pptx_private_texts(pptx_bytes, f)?;
    if private.is_empty() {
        return Ok(());
    }
    let figure = weavon_unplot::parse_pdf(pdf_bytes).map_err(|_| live::Error::Readback)?;
    let extracted = figure
        .text
        .iter()
        .map(|t| t.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    let normalized = extracted.split_whitespace().collect::<Vec<_>>().join(" ");
    let normalized_lower = normalized.to_ascii_lowercase();
    for secret in private {
        let needle = secret.split_whitespace().collect::<Vec<_>>().join(" ");
        if normalized_lower.contains(&needle.to_ascii_lowercase()) {
            return Err(live::Error::Readback);
        }
    }
    Ok(())
}

/// Reads each distinct set of files one time. A plan, its publication and its
/// verification all ask for the same two inventories.
pub(crate) struct Files<'a> {
    native: Native<Press<'a>>,
    read: Vec<(Vec<(String, Digest32)>, Inventory)>,
}
impl<'a> Files<'a> {
    pub fn host_mut(&mut self) -> &mut Press<'a> {
        &mut self.native.host
    }
    fn derivations(&self) -> &Derivations {
        &self.native.derivations
    }
}
impl Formats for Files<'_> {
    fn inventory(&mut self, s: &live::Snapshot, f: &mut Fuel) -> live::Result<Inventory> {
        let mut key = Vec::with_capacity(s.present().len());
        for id in s.present() {
            f.reserve(id.len() + 64)?;
            key.push((id.clone(), s.revision(id)?.digest));
        }
        if let Some((_, known)) = self.read.iter().find(|(k, _)| *k == key) {
            f.reserve(known.nodes.len() * 2048)?;
            return Ok(known.clone());
        }
        let new = self.native.inventory(s, f)?;
        f.reserve(new.nodes.len() * 2048)?;
        self.read.truncate(1);
        self.read.push((key, new.clone()));
        Ok(new)
    }
    fn rewrite(&mut self, p: Projection<'_>, f: &mut Fuel) -> live::Result<Vec<u8>> {
        self.native.rewrite(p, f)
    }
    fn verify_derived(
        &mut self,
        source: &str,
        output: &str,
        s: &live::Snapshot,
        f: &mut Fuel,
    ) -> live::Result<()> {
        self.native.verify_derived(source, output, s, f)
    }
    fn authenticate(&mut self, d: &Decision, f: &mut Fuel) -> live::Result<()> {
        self.native.authenticate(d, f)
    }
}

pub(crate) struct Graph<'a> {
    pub io: Files<'a>,
    edges: Vec<Edge>,
    reviewer: String,
    unwatched: Vec<String>,
    pdf_targets: Vec<String>,
}

impl<'a> Graph<'a> {
    pub fn read_with_pdf(
        data: &[u8],
        reviewer: &str,
        pdf: &'a mut dyn PdfExportPort,
        f: &mut Fuel,
    ) -> Result<Self> {
        let doc = JsonValue::parse_bytes(data, f).map_err(|_| Error::Invalid)?;
        let JsonKind::Object(count @ 1..=4096) = doc.root().kind() else {
            return Err(Error::Invalid);
        };
        let mut native = Native {
            sites: BTreeMap::new(),
            derivations: BTreeSet::new(),
            host: Press::new(pdf),
        };
        let mut edges = Vec::new();
        let mut unwatched = BTreeSet::new();
        let mut pdf_targets = Vec::new();
        for index in 0..count {
            let (id, row) = doc.root().field(index).ok_or(Error::Invalid)?;
            let at = |i| row.element(i).ok_or(Error::Invalid);
            let locator = string(at(1)?)?.to_owned();
            let unit_id = string(at(2)?)?.to_owned();
            let scale = number(at(3)?)?;
            let JsonKind::Array(len) = row.kind() else {
                return Err(Error::Invalid);
            };
            let kind = string(at(0)?)?;
            let (kind, rule, expected) = match kind {
                "cell" => (Kind::XlsxCell, None, 4),
                "table" | "tex" | "pdf" => {
                    let kind = match kind {
                        "table" => Kind::DocxTableCell,
                        "tex" => Kind::TexMacroOrValue,
                        _ => {
                            let file = locator
                                .split_once('#')
                                .map(|(s, _)| s)
                                .filter(|s| s.ends_with(".pdf"))
                                .ok_or(Error::Invalid)?;
                            pdf_targets.push(file.to_owned());
                            Kind::PdfExtractedValue
                        }
                    };
                    if len == 5 {
                        (kind, Some(Rule::Copy), 5)
                    } else {
                        (
                            kind,
                            Some(rounding(string(at(5)?)?, number(at(6)?)?, scale)?),
                            7,
                        )
                    }
                }
                "claim" => (Kind::DocxProseClaim, Some(Rule::Describes), 5),
                "test" => {
                    native.host.notes.insert(id.to_owned(), Note::Test(scale));
                    (Kind::StatisticalAssertion, Some(Rule::SignTest), 5)
                }
                "citation" => {
                    let digest =
                        |i| Digest32::from_hex(string(at(i)?)?).map_err(|_| Error::Invalid);
                    native
                        .host
                        .notes
                        .insert(id.to_owned(), Note::Citation(digest(5)?, digest(6)?));
                    (Kind::Citation, Some(Rule::Cites), 7)
                }
                "chart" => (
                    Kind::PptxChartPoint {
                        series: number(at(5)?)?,
                        point: number(at(6)?)?,
                    },
                    Some(Rule::Plot),
                    7,
                ),
                "formula" => (
                    Kind::Formula(string(at(5)?)?.to_owned()),
                    Some(match string(at(6)?)? {
                        "difference" => Rule::Difference,
                        "sum" => Rule::Sum,
                        "ratio" => Rule::Ratio,
                        _ => return Err(Error::Invalid),
                    }),
                    7,
                ),
                _ => return Err(Error::Invalid),
            };
            if len != expected || id.starts_with(WATCH) || locator.starts_with(DIRECTIONS) {
                return Err(Error::Invalid);
            }
            if let Some(rule) = rule {
                let input = at(4)?;
                let JsonKind::Array(n @ 1..=120) = input.kind() else {
                    return Err(Error::Invalid);
                };
                let inputs = (0..n)
                    .map(|i| Ok(string(input.element(i).ok_or(Error::Invalid)?)?.to_owned()))
                    .collect::<Result<_>>()?;
                let authority = if matches!(kind, Kind::Formula(_)) {
                    unwatched.insert(id.to_owned());
                    Authority::Formula
                } else {
                    Authority::Confirmed {
                        reviewer: reviewer.to_owned(),
                    }
                };
                edges.push(Edge {
                    target: id.to_owned(),
                    inputs,
                    rule,
                    authority,
                });
            }
            native.sites.insert(
                id.to_owned(),
                Site {
                    locator,
                    kind,
                    unit_id,
                    scale,
                },
            );
        }
        for edge in edges.iter().filter(|e| e.rule == Rule::Describes) {
            for input in &edge.inputs {
                unwatched.remove(input);
            }
        }
        Ok(Self {
            io: Files {
                native,
                read: Vec::new(),
            },
            edges,
            reviewer: reviewer.to_owned(),
            unwatched: unwatched.into_iter().collect(),
            pdf_targets,
        })
    }

    /// The formulas that no claim describes.
    pub fn unwatched(&self) -> &[String] {
        &self.unwatched
    }

    /// The current statement for each unwatched formula, in order.
    pub fn statements(&self, now: &live::Evaluation) -> Result<Vec<(&str, String)>> {
        self.unwatched
            .iter()
            .map(|id| {
                let node = now.before.get(id).ok_or(Error::Invalid)?;
                Ok((id.as_str(), statement(node)?.0))
            })
            .collect()
    }

    /// Hold each unwatched formula to its recorded direction, so that a
    /// reversal needs a review in the same way as a reversal of a claim.
    pub fn watch(&mut self) {
        for (i, id) in self.unwatched.iter().enumerate() {
            let watch = format!("{WATCH}{id}");
            self.edges.push(Edge {
                target: watch.clone(),
                inputs: vec![id.clone()],
                rule: Rule::Describes,
                authority: Authority::Confirmed {
                    reviewer: self.reviewer.clone(),
                },
            });
            let native = &mut self.io.native;
            native.host.notes.insert(watch.clone(), Note::Direction);
            native.sites.insert(
                watch,
                Site {
                    locator: format!("{DIRECTIONS}#b{}", 2 * i + 3),
                    kind: Kind::DocxProseClaim,
                    unit_id: String::new(),
                    scale: 0,
                },
            );
        }
    }

    pub fn plan(
        &mut self,
        base: &live::Snapshot,
        update: Option<(&str, i128)>,
        claim_overrides: &BTreeMap<String, String>,
        f: &mut Fuel,
    ) -> Result<live::Plan> {
        for pdf_file in &self.pdf_targets {
            let Some(stem) = pdf_file.strip_suffix(".pdf") else {
                return Err(Error::Invalid);
            };
            let mut candidates = Vec::new();
            for ext in ["tex", "docx", "pptx", "md"] {
                let source = format!("{stem}.{ext}");
                if base.revision(&source).is_ok() {
                    candidates.push(source);
                }
            }
            if candidates.len() != 1 {
                return Err(Error::Invalid);
            }
            self.io
                .native
                .derivations
                .insert((candidates[0].clone(), pdf_file.clone()));
        }
        for key in claim_overrides.keys() {
            if !matches!(
                self.io.native.sites.get(key).map(|s| &s.kind),
                Some(Kind::DocxProseClaim)
            ) || self.io.native.host.notes.contains_key(key)
            {
                return Err(Error::Invalid);
            }
        }
        let mut changes = BTreeMap::new();
        if let Some((id, value)) = update {
            if !matches!(
                self.io.native.sites.get(id).map(|s| &s.kind),
                Some(Kind::XlsxCell)
            ) {
                return Err(Error::Invalid);
            }
            changes.insert(id.to_owned(), Value::Number(value));
        }
        for (source, output) in self.io.derivations().clone() {
            self.io.native.host.verify_pdf(&source, &output, base, f)?;
        }
        let inv = self.io.inventory(base, f)?;
        let (numbers, claims) = inv
            .nodes
            .into_iter()
            .partition::<BTreeMap<_, _>, _>(|(_, n)| n.site.kind.numeric());
        let numeric = self
            .edges
            .iter()
            .filter(|e| numbers.contains_key(&e.target))
            .cloned()
            .collect::<Vec<_>>();
        let evaluated = live::evaluate(&numbers, &numeric, &changes, f)?;
        for e in self.edges.iter().filter(|e| e.rule == Rule::Describes) {
            let [input] = e.inputs.as_slice() else {
                return Err(Error::Invalid);
            };
            let old = evaluated.before.get(input).ok_or(Error::Invalid)?;
            let new = evaluated.after.get(input).ok_or(Error::Invalid)?;
            let Some(Value::Claim { text, .. }) = claims.get(&e.target).map(|n| &n.value) else {
                return Err(Error::Invalid);
            };
            if let Some(override_text) = claim_overrides.get(&e.target) {
                let dir = classify_override_direction(override_text).ok_or(Error::Invalid)?;
                if dir != direction(new)? {
                    return Err(Error::Invalid);
                }
                self.io
                    .native
                    .host
                    .override_claims
                    .insert(e.target.clone(), (override_text.clone(), dir));
                if override_text != text {
                    changes.insert(
                        e.target.clone(),
                        Value::Claim {
                            text: override_text.clone(),
                            direction: dir,
                            claims_significance: false,
                        },
                    );
                }
                continue;
            }
            let say = |node| match self.io.native.host.notes.get(&e.target) {
                Some(Note::Direction) => statement(node),
                _ => claim(text, node, base),
            };
            if say(old)?.0 != *text {
                return Err(Error::Invalid);
            }
            let (now, direction) = say(new)?;
            if now != *text {
                changes.insert(
                    e.target.clone(),
                    Value::Claim {
                        text: now,
                        direction,
                        claims_significance: false,
                    },
                );
            }
        }
        drop(evaluated);
        drop(claims);
        drop(numbers);
        let plan = live::prepare(
            live::Request {
                snapshot: base,
                edges: &self.edges,
                changes: &changes,
            },
            &mut self.io,
            f,
        )?;
        self.io
            .host_mut()
            .authorized
            .extend(plan.confirmations().iter().cloned());
        Ok(plan)
    }
}

fn rounding(tie: &str, precision: u8, scale: i8) -> Result<Rule> {
    Ok(Rule::Rounded {
        precision,
        display_scale_pow10: i8::try_from(precision)
            .ok()
            .and_then(|p| scale.checked_add(p))
            .ok_or(Error::Invalid)?,
        tie_rule: match tie {
            "half_even" => Tie::HalfEven,
            "half_away_from_zero" => Tie::HalfAwayFromZero,
            _ => return Err(Error::Invalid),
        },
    })
}

/// Digits with the marks that a printed amount can have.
fn figure(text: &str) -> bool {
    let places = text.split_once('.').map_or(0, |(_, tail)| {
        tail.bytes().take_while(u8::is_ascii_digit).count()
    });
    text.chars()
        .all(|c| c.is_ascii_digit() || "$£€¥,.()%-".contains(c))
        && i8::try_from(places).is_ok_and(|n| live::coefficient(text, -n).is_ok())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct VerbFamily {
    up: &'static str,
    down: &'static str,
    flat: &'static str,
}

const VERB_FAMILIES: &[VerbFamily] = &[
    VerbFamily {
        up: "rose",
        down: "fell",
        flat: "stayed flat",
    },
    VerbFamily {
        up: "grew",
        down: "fell",
        flat: "stayed flat",
    },
    VerbFamily {
        up: "grew",
        down: "shrank",
        flat: "stayed flat",
    },
    VerbFamily {
        up: "increased",
        down: "decreased",
        flat: "remained unchanged",
    },
    VerbFamily {
        up: "increased",
        down: "declined",
        flat: "remained unchanged",
    },
    VerbFamily {
        up: "climbed",
        down: "dropped",
        flat: "held steady",
    },
    VerbFamily {
        up: "gained",
        down: "lost",
        flat: "was unchanged",
    },
    VerbFamily {
        up: "expanded",
        down: "contracted",
        flat: "remained flat",
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClaimTemplate {
    TwoSentenceNetChange,
    SingleSentenceByAmount,
    SingleSentenceDirectAmount,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ParsedClaim<'a> {
    subject: &'a str,
    family_index: usize,
    direction: Direction,
    template: ClaimTemplate,
    amount_like: &'a str,
}

fn valid_subject(subject: &str) -> bool {
    !subject.is_empty()
        && subject.trim() == subject
        && subject.chars().any(char::is_alphabetic)
        && subject
            .chars()
            .all(|c| c.is_alphabetic() || c.is_ascii_digit() || matches!(c, ' ' | '-' | '\'' | ','))
}

fn match_subject_verb(head: &str) -> Option<(&str, usize, Direction)> {
    for (idx, fam) in VERB_FAMILIES.iter().enumerate() {
        for (verb, dir) in [
            (fam.up, Direction::Up),
            (fam.down, Direction::Down),
            (fam.flat, Direction::Flat),
        ] {
            if let Some(prefix) = head.strip_suffix(verb)
                && let Some(subject) = prefix.strip_suffix(' ')
                && valid_subject(subject)
            {
                return Some((subject, idx, dir));
            }
        }
    }
    None
}

fn parse_claim(text: &str) -> live::Result<ParsedClaim<'_>> {
    let body = text.strip_suffix('.').ok_or(live::Error::MissingEvidence)?;
    if let Some((head, amount_like)) = body.rsplit_once(". Net change was ") {
        if !figure(amount_like) {
            return Err(live::Error::Invalid);
        }
        let (subject, family_index, direction) =
            match_subject_verb(head).ok_or(live::Error::MissingEvidence)?;
        return Ok(ParsedClaim {
            subject,
            family_index,
            direction,
            template: ClaimTemplate::TwoSentenceNetChange,
            amount_like,
        });
    }
    if let Some((head, amount_like)) = body.rsplit_once(" by ")
        && figure(amount_like)
        && let Some((subject, family_index, direction)) = match_subject_verb(head)
    {
        return Ok(ParsedClaim {
            subject,
            family_index,
            direction,
            template: ClaimTemplate::SingleSentenceByAmount,
            amount_like,
        });
    }
    if let Some((head, amount_like)) = body.rsplit_once(' ')
        && figure(amount_like)
        && let Some((subject, family_index, direction)) = match_subject_verb(head)
    {
        return Ok(ParsedClaim {
            subject,
            family_index,
            direction,
            template: ClaimTemplate::SingleSentenceDirectAmount,
            amount_like,
        });
    }
    Err(live::Error::MissingEvidence)
}

fn contains_phrase(haystack_words: &[String], phrase: &str) -> bool {
    let needle: Vec<&str> = phrase.split_whitespace().collect();
    if needle.is_empty() || haystack_words.len() < needle.len() {
        return false;
    }
    haystack_words
        .windows(needle.len())
        .any(|w| w.iter().zip(&needle).all(|(a, b)| a == b))
}

fn classify_override_direction(text: &str) -> Option<Direction> {
    let words: Vec<String> = text
        .split(|c: char| !c.is_alphabetic())
        .filter(|w| !w.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    let (mut up, mut down, mut flat) = (false, false, false);
    for fam in VERB_FAMILIES {
        if contains_phrase(&words, fam.up) {
            up = true;
        }
        if contains_phrase(&words, fam.down) {
            down = true;
        }
        if contains_phrase(&words, fam.flat) {
            flat = true;
        }
    }
    match (up, down, flat) {
        (true, false, false) => Some(Direction::Up),
        (false, true, false) => Some(Direction::Down),
        (false, false, true) => Some(Direction::Flat),
        _ => None,
    }
}

fn render_claim(
    parsed: ParsedClaim<'_>,
    node: &Node,
    base: &live::Snapshot,
) -> live::Result<(String, Direction)> {
    let dir = direction(node)?;
    let fam = VERB_FAMILIES[parsed.family_index];
    let verb = match dir {
        Direction::Up => fam.up,
        Direction::Down => fam.down,
        Direction::Flat => fam.flat,
    };
    let amt = amount(node, parsed.amount_like, base)?;
    let rendered = match parsed.template {
        ClaimTemplate::TwoSentenceNetChange => {
            format!("{} {verb}. Net change was {amt}.", parsed.subject)
        }
        ClaimTemplate::SingleSentenceByAmount => {
            format!("{} {verb} by {amt}.", parsed.subject)
        }
        ClaimTemplate::SingleSentenceDirectAmount => {
            format!("{} {verb} {amt}.", parsed.subject)
        }
    };
    Ok((rendered, dir))
}

fn direction(node: &Node) -> live::Result<Direction> {
    match node.value {
        Value::Number(x) => Ok(match x.signum() {
            1 => Direction::Up,
            -1 => Direction::Down,
            _ => Direction::Flat,
        }),
        _ => Err(live::Error::Invalid),
    }
}

/// The value in the style of an amount that is already on the page. It keeps
/// the currency mark, the grouping, the decimal places and the percent sign.
fn amount(node: &Node, like: &str, base: &live::Snapshot) -> live::Result<String> {
    let nodes = Nodes::from([(
        String::new(),
        Node {
            site: Site {
                kind: Kind::TexMacroOrValue,
                ..node.site.clone()
            },
            value: node.value.clone(),
        },
    )]);
    Projection {
        base,
        file: "",
        before: &nodes,
        after: &nodes,
        sources: &BTreeMap::new(),
        raw_text: &BTreeMap::from([(String::new(), like.to_owned())]),
        edits: Vec::new(),
    }
    .replacement("")
}

/// The sentence that describes `node` with the subject and style of `text`.
fn claim(text: &str, node: &Node, base: &live::Snapshot) -> live::Result<(String, Direction)> {
    render_claim(parse_claim(text)?, node, base)
}

const SIDES: [(Direction, &str); 3] = [
    (Direction::Up, "positive"),
    (Direction::Down, "negative"),
    (Direction::Flat, "zero"),
];

fn statement(node: &Node) -> live::Result<(String, Direction)> {
    let now = direction(node)?;
    let (_, side) = SIDES
        .into_iter()
        .find(|(d, _)| *d == now)
        .ok_or(live::Error::Invalid)?;
    Ok((format!("The value is {side}."), now))
}

/// Read a result such as `up p=1/32 CI=[1,6]`.
fn paired(text: &str, scale: i8) -> Option<SignTest> {
    let (name, rest) = text.split_once(" p=")?;
    let (p, ci) = rest.split_once(" CI=[")?;
    let (num, den) = p.split_once('/')?;
    let (low, high) = ci.strip_suffix(']')?.split_once(',')?;
    let (num, den) = (num.parse::<u128>().ok()?, den.parse::<u128>().ok()?);
    let limit = |s| live::coefficient(s, scale).ok();
    Some(SignTest {
        direction: [Direction::Up, Direction::Down, Direction::Flat]
            .into_iter()
            .find(|d| d.name() == name)?,
        num,
        den,
        ci_low: limit(low)?,
        ci_high: limit(high)?,
        significant: num.checked_mul(20)? <= den,
    })
}

/// What a line of text means, for the kinds that a claim does not cover.
enum Note {
    Direction,
    Test(i8),
    Citation(Digest32, Digest32),
}

pub(crate) struct Press<'a> {
    pub authorized: BTreeSet<Decision>,
    notes: BTreeMap<String, Note>,
    override_claims: BTreeMap<String, (String, Direction)>,
    pdf: &'a mut dyn PdfExportPort,
}

impl<'a> Press<'a> {
    fn new(pdf: &'a mut dyn PdfExportPort) -> Self {
        Self {
            authorized: BTreeSet::new(),
            notes: BTreeMap::new(),
            override_claims: BTreeMap::new(),
            pdf,
        }
    }
}

impl Host for Press<'_> {
    fn authenticate(&mut self, d: &Decision, f: &mut Fuel) -> live::Result<()> {
        f.step(1)?;
        self.authorized
            .contains(d)
            .then_some(())
            .ok_or(live::Error::MissingEvidence)
    }
    fn interpret(&mut self, id: &str, text: &str, f: &mut Fuel) -> live::Result<Value> {
        f.step(text.len())?;
        let direction = match self.notes.get(id) {
            None => {
                if let Some((expected, dir)) = self.override_claims.get(id)
                    && expected == text
                {
                    *dir
                } else if let Ok(parsed) = parse_claim(text) {
                    parsed.direction
                } else {
                    classify_override_direction(text).ok_or(live::Error::MissingEvidence)?
                }
            }
            Some(Note::Direction) => {
                let side = text
                    .strip_prefix("The value is ")
                    .and_then(|t| t.strip_suffix('.'));
                SIDES
                    .into_iter()
                    .find(|(_, name)| Some(*name) == side)
                    .ok_or(live::Error::MissingEvidence)?
                    .0
            }
            Some(Note::Test(scale)) => {
                return paired(text, *scale)
                    .map(Value::Test)
                    .ok_or(live::Error::MissingEvidence);
            }
            Some(Note::Citation(edition, support)) => {
                return Ok(Value::Citation {
                    text: text.to_owned(),
                    edition: *edition,
                    support: *support,
                });
            }
        };
        Ok(Value::Claim {
            text: text.to_owned(),
            direction,
            claims_significance: false,
        })
    }
    fn render_pdf(&mut self, p: live::Projection<'_>, f: &mut Fuel) -> live::Result<Vec<u8>> {
        self.pdf.render_pdf(p, f)
    }
    fn verify_pdf(
        &mut self,
        source: &str,
        output: &str,
        s: &live::Snapshot,
        f: &mut Fuel,
    ) -> live::Result<()> {
        self.pdf.verify_pdf(source, output, s, f)
    }
}

fn article(bytes: &[u8]) -> live::Result<Vec<&str>> {
    let raw = std::str::from_utf8(bytes).map_err(|_| live::Error::Invalid)?;
    let value = raw
        .trim()
        .strip_prefix("\\documentclass{article}\n\\begin{document}\n")
        .and_then(|s| s.strip_suffix("\n\\end{document}"))
        .ok_or(live::Error::MissingEvidence)?;
    let mut lines = Vec::new();
    for line in value.lines().filter(|s| !s.is_empty()) {
        let label = line
            .bytes()
            .all(|b| b.is_ascii_alphabetic() || b" .,:-".contains(&b));
        if lines.len() >= 24
            || line.trim() != line
            || line.len() > 44
            || !(label || line.is_ascii() && figure(line))
        {
            return Err(live::Error::Invalid);
        }
        lines.push(line);
    }
    if lines.is_empty() {
        return Err(live::Error::Invalid);
    }
    Ok(lines)
}

fn sheet(lines: &[&str]) -> Vec<u8> {
    let mut stream = String::new();
    for (i, line) in lines.iter().enumerate() {
        if i > 0 {
            stream.push('\n')
        }
        let y = 720 - i * 26;
        stream.push_str(&format!("BT /F1 12 Tf 72 {y} Td ({line}) Tj ET"));
    }
    let content = format!(
        "<< /Length {} >>\nstream\n{stream}\nendstream",
        stream.len()
    );
    let mut out = String::from("%PDF-1.4\n");
    let mut xref = String::from("xref\n0 6\n0000000000 65535 f \n");
    for (i,object) in [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Count 1 /Kids [3 0 R] >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>",
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
        &content
    ].iter().enumerate(){
        xref.push_str(&format!("{:010} 00000 n \n",out.len()));
        out.push_str(&format!("{} 0 obj\n{object}\nendobj\n",i+1));
    }
    out.push_str(&format!(
        "{xref}trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n",
        out.len()
    ));
    out.into_bytes()
}
