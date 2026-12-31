//! Reads the calculations that a filer declares in an XBRL 2.1 linkbase.

use std::collections::{HashMap, HashSet};

use crate::decimal::Decimal;
use crate::document::{Document, Revision, check_names};
use crate::error::{Error, ErrorKind};
use crate::xml::{Event, Reader, Tag};

const LINK: &str = "http://www.xbrl.org/2003/linkbase";
const XLINK: &str = "http://www.w3.org/1999/xlink";
const SCHEMA: &str = "http://www.w3.org/2001/XMLSchema";
const DEFAULT_ROLE: &str = "http://www.xbrl.org/2003/role/link";
const SUMMATION: [&str; 2] = [
    "http://www.xbrl.org/2003/arcrole/summation-item",
    "https://xbrl.org/2023/arcrole/summation-item",
];
const MAX_RELATIONSHIPS: usize = 1_000_000;

/// The calculations of one taxonomy.
#[derive(Debug, Clone)]
pub struct Calculations {
    pub(crate) revisions: Vec<Revision>,
    pub(crate) calculations: Vec<Calculation>,
    elements: HashMap<ConceptRef, (String, String)>,
}

/// One total and the parts that add up to it, in one role.
#[derive(Debug, Clone)]
pub struct Calculation {
    /// The role of the extended link, for example the balance sheet.
    pub role: String,
    /// The concept of the total.
    pub total: ConceptRef,
    /// The parts, in the declared order.
    pub parts: Vec<Part>,
    /// The reason why the calculation cannot be checked.
    pub defect: Option<Defect>,
}

/// One part of a calculation.
#[derive(Debug, Clone)]
pub struct Part {
    /// The concept of the part.
    pub concept: ConceptRef,
    /// The number that multiplies the part. It is never 0.
    pub weight: Decimal,
}

/// The element declaration that a linkbase points to.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ConceptRef {
    /// The last segment of the path of the schema.
    pub file: String,
    /// The `id` of the element declaration, for example `us-gaap_Revenues`.
    pub id: String,
}

/// A calculation that XBRL does not permit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Defect {
    /// The total is a part of itself, directly or through other totals.
    Circular,
    /// One concept is a part two times.
    RepeatedPart,
}

/// One effective arc from a total to a part.
struct Relationship {
    total: ConceptRef,
    part: ConceptRef,
    weight: Decimal,
    order: Decimal,
    priority: i64,
    is_prohibited: bool,
}

struct Arc {
    network: usize,
    from: String,
    to: String,
    weight: Decimal,
    order: Decimal,
    priority: i64,
    is_prohibited: bool,
}

#[derive(Default)]
struct Link {
    role: String,
    networks: [Option<usize>; SUMMATION.len()],
    locators: HashMap<String, Vec<ConceptRef>>,
    arcs: Vec<Arc>,
}

/// The arcs of one role and one arc role.
struct Network {
    role: String,
    relationships: Vec<Relationship>,
}

#[derive(Default)]
struct Networks {
    items: Vec<Network>,
    positions: HashMap<(String, usize), usize>,
}

impl Networks {
    fn position(&mut self, role: &str, arc_role: usize) -> usize {
        *self
            .positions
            .entry((role.to_owned(), arc_role))
            .or_insert_with(|| {
                self.items.push(Network {
                    role: role.to_owned(),
                    relationships: Vec::new(),
                });
                self.items.len() - 1
            })
    }
}

impl Calculations {
    /// Reads calculation linkbases and schemas.
    ///
    /// A schema can hold linkbases. Its element declarations also give the exact
    /// name for each `id` that a linkbase points to. With no schema, the `id`
    /// must have the usual form `prefix_LocalName`.
    ///
    /// # Errors
    ///
    /// Two documents have the same name, a document is not readable XML, or an
    /// arc has no weight or no locator. See [`ErrorKind`].
    pub fn read(documents: &[Document<'_>]) -> Result<Self, Error> {
        check_names(documents)?;
        let mut elements = HashMap::new();
        let mut networks = Networks::default();
        let mut count = 0;
        for document in documents {
            read_document(document, &mut elements, &mut networks, &mut count)?;
        }
        Ok(Calculations {
            revisions: documents.iter().map(Document::revision).collect(),
            calculations: networks
                .items
                .into_iter()
                .flat_map(Network::into_calculations)
                .collect(),
            elements,
        })
    }

    /// The calculations, in the order of the linkbases.
    pub fn iter(&self) -> std::slice::Iter<'_, Calculation> {
        self.calculations.iter()
    }

    /// The namespace and the local name that a schema declares.
    pub(crate) fn declared_name(&self, concept: &ConceptRef) -> Option<(&str, &str)> {
        self.elements
            .get(concept)
            .map(|(namespace, local)| (namespace.as_str(), local.as_str()))
    }
}

impl<'a> IntoIterator for &'a Calculations {
    type Item = &'a Calculation;
    type IntoIter = std::slice::Iter<'a, Calculation>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

fn read_document(
    document: &Document<'_>,
    elements: &mut HashMap<ConceptRef, (String, String)>,
    networks: &mut Networks,
    count: &mut usize,
) -> Result<(), Error> {
    let mut reader = Reader::new(document)?;
    let file = last_segment(document.name());
    let mut target_namespace = String::new();
    let mut depth = 0;
    let mut link: Option<(usize, Link)> = None;
    loop {
        match reader.next()? {
            Event::Start(tag) => {
                depth += 1;
                if tag.is(SCHEMA, "schema") {
                    target_namespace = tag
                        .attribute("targetNamespace")
                        .unwrap_or_default()
                        .to_owned();
                } else if tag.is(SCHEMA, "element")
                    && let (Some(name), Some(id)) = (tag.token("name"), tag.token("id"))
                {
                    let concept = ConceptRef {
                        file: file.to_owned(),
                        id: id.to_owned(),
                    };
                    elements.insert(concept, (target_namespace.clone(), name.to_owned()));
                } else if tag.is(LINK, "calculationLink") {
                    if link.is_some() {
                        return Err(reader.error(ErrorKind::Linkbase(
                            "a calculation link contains another calculation link",
                        )));
                    }
                    let role = tag
                        .attribute_in(XLINK, "role")
                        .map_or(DEFAULT_ROLE, str::trim);
                    let role = role.to_owned();
                    link = Some((
                        depth,
                        Link {
                            role,
                            ..Link::default()
                        },
                    ));
                } else if let Some((_, link)) = &mut link {
                    link.read(&tag, networks)
                        .map_err(|kind| reader.error(kind))?;
                }
            }
            Event::End => {
                if let Some((_, link)) = link.take_if(|(start, _)| *start == depth) {
                    link.resolve(&mut networks.items, count)
                        .map_err(|kind| reader.error(kind))?;
                }
                depth -= 1;
            }
            Event::Text(_) => {}
            Event::Eof => return Ok(()),
        }
    }
}

impl Link {
    fn read(&mut self, tag: &Tag<'_>, networks: &mut Networks) -> Result<(), ErrorKind> {
        let xlink = |name, problem| {
            tag.attribute_in(XLINK, name)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .ok_or(ErrorKind::Linkbase(problem))
        };
        if tag.is(LINK, "loc") {
            let label = xlink("label", "a locator has no label")?;
            let href = xlink("href", "a locator has no address")?;
            let (path, id) = href
                .split_once('#')
                .filter(|(_, id)| !id.is_empty() && !id.contains('#'))
                .ok_or(ErrorKind::Linkbase("a locator names no element"))?;
            self.locators
                .entry(label.to_owned())
                .or_default()
                .push(ConceptRef {
                    file: last_segment(path).to_owned(),
                    id: id.to_owned(),
                });
        } else if tag.is(LINK, "calculationArc") {
            let arc_role = tag
                .attribute_in(XLINK, "arcrole")
                .map_or(SUMMATION[0], str::trim);
            let Some(arc_role) = SUMMATION.iter().position(|known| *known == arc_role) else {
                return Ok(());
            };
            let role = &self.role;
            let network =
                *self.networks[arc_role].get_or_insert_with(|| networks.position(role, arc_role));
            let number = |name| tag.token(name).map(Decimal::parse);
            self.arcs.push(Arc {
                network,
                from: xlink("from", "an arc has no start")?.to_owned(),
                to: xlink("to", "an arc has no end")?.to_owned(),
                weight: number("weight")
                    .flatten()
                    .filter(|weight| !weight.is_zero())
                    .ok_or(ErrorKind::Linkbase(
                        "an arc has no weight, or its weight is 0",
                    ))?,
                order: number("order")
                    .unwrap_or(Some(Decimal::ONE))
                    .ok_or(ErrorKind::Linkbase(
                        "an arc has an order that is not a number",
                    ))?,
                priority: match tag.token("priority") {
                    None => 0,
                    Some(priority) => priority.parse().map_err(|_| {
                        ErrorKind::Linkbase("an arc has a priority that is not an integer")
                    })?,
                },
                is_prohibited: match tag.token("use") {
                    None | Some("optional") => false,
                    Some("prohibited") => true,
                    _ => return Err(ErrorKind::Linkbase("an arc has an invalid use attribute")),
                },
            });
        }
        Ok(())
    }

    fn resolve(self, networks: &mut [Network], count: &mut usize) -> Result<(), ErrorKind> {
        for arc in &self.arcs {
            let (Some(totals), Some(parts)) =
                (self.locators.get(&arc.from), self.locators.get(&arc.to))
            else {
                return Err(ErrorKind::Linkbase(
                    "an arc names a label that no locator has",
                ));
            };
            *count += totals.len().saturating_mul(parts.len());
            if *count > MAX_RELATIONSHIPS {
                return Err(ErrorKind::Limit("1000000 calculation arcs"));
            }
            let relationships = &mut networks[arc.network].relationships;
            for total in totals {
                relationships.extend(parts.iter().map(|part| Relationship {
                    total: total.clone(),
                    part: part.clone(),
                    weight: arc.weight,
                    order: arc.order,
                    priority: arc.priority,
                    is_prohibited: arc.is_prohibited,
                }));
            }
        }
        Ok(())
    }
}

impl Network {
    fn into_calculations(self) -> Vec<Calculation> {
        let role = self.role;
        let effective = effective(self.relationships);
        let circular = circular_nodes(&effective);
        let mut calculations: Vec<Calculation> = Vec::new();
        let mut parts: Vec<Vec<Relationship>> = Vec::new();
        let mut positions: HashMap<ConceptRef, usize> = HashMap::new();
        for relationship in effective {
            let position = *positions
                .entry(relationship.total.clone())
                .or_insert_with(|| {
                    parts.push(Vec::new());
                    parts.len() - 1
                });
            parts[position].push(relationship);
        }
        for mut parts in parts {
            parts.sort_by(|a, b| a.order.to_f64().total_cmp(&b.order.to_f64()));
            let mut names: Vec<&ConceptRef> = parts.iter().map(|item| &item.part).collect();
            names.sort_by_key(|concept| (&concept.file, &concept.id));
            let Some(total) = parts.first().map(|item| item.total.clone()) else {
                continue;
            };
            let defect = if circular.contains(&total) {
                Some(Defect::Circular)
            } else if names.windows(2).any(|pair| pair[0] == pair[1]) {
                Some(Defect::RepeatedPart)
            } else {
                None
            };
            calculations.push(Calculation {
                role: role.clone(),
                total,
                parts: parts
                    .into_iter()
                    .map(|item| Part {
                        concept: item.part,
                        weight: item.weight,
                    })
                    .collect(),
                defect,
            });
        }
        calculations
    }
}

/// Applies the rules of XBRL 2.1 for prohibited and overridden arcs, section
/// 3.5.3.9.7.5.
fn effective(relationships: Vec<Relationship>) -> Vec<Relationship> {
    let mut winners: HashMap<(ConceptRef, ConceptRef, Decimal, Decimal), usize> = HashMap::new();
    for (index, item) in relationships.iter().enumerate() {
        let key = (
            item.total.clone(),
            item.part.clone(),
            item.weight,
            item.order,
        );
        winners
            .entry(key)
            .and_modify(|winner| {
                let known = &relationships[*winner];
                if (item.priority, item.is_prohibited) > (known.priority, known.is_prohibited) {
                    *winner = index;
                }
            })
            .or_insert(index);
    }
    let winners: HashSet<usize> = winners.into_values().collect();
    relationships
        .into_iter()
        .enumerate()
        .filter(|(index, item)| winners.contains(index) && !item.is_prohibited)
        .map(|(_, item)| item)
        .collect()
}

/// Finds strongly connected components without recursive calls.
fn circular_nodes(relationships: &[Relationship]) -> HashSet<ConceptRef> {
    let mut forward = HashMap::<_, Vec<_>>::new();
    let mut reverse = HashMap::<_, Vec<_>>::new();
    let mut circular = HashSet::new();
    for item in relationships {
        forward.entry(&item.total).or_default().push(&item.part);
        reverse.entry(&item.part).or_default().push(&item.total);
        if item.total == item.part {
            circular.insert(item.total.clone());
        }
    }

    let mut seen = HashSet::new();
    let mut finished = Vec::new();
    let mut stack = Vec::new();
    for start in forward.keys().copied() {
        stack.push((start, false));
        while let Some((node, leaving)) = stack.pop() {
            if leaving {
                finished.push(node);
            } else if seen.insert(node) {
                stack.push((node, true));
                if let Some(parts) = forward.get(node) {
                    stack.extend(parts.iter().map(|part| (*part, false)));
                }
            }
        }
    }

    let mut component = Vec::new();
    for start in finished.into_iter().rev() {
        if !seen.remove(start) {
            continue;
        }
        component.push(start);
        let mut index = 0;
        while let Some(node) = component.get(index) {
            if let Some(totals) = reverse.get(node) {
                component.extend(totals.iter().copied().filter(|total| seen.remove(total)));
            }
            index += 1;
        }
        if component.len() > 1 {
            circular.extend(component.iter().copied().cloned());
        }
        component.clear();
    }
    circular
}

fn last_segment(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}
