//! PREMIS preservation metadata, versions 2 and 3. It describes objects, the
//! events that changed or checked them, and the agents of the events.

use std::collections::{HashMap, HashSet};

use weavon_archive::xml::XmlElement;
use weavon_plugin_kit::doc::{Cell, concat, join};
use weavon_plugin_kit::work::{Kept, check_fuel, push};
use weavon_plugin_kit::xml::local;
use weavon_plugin_sdk::{Failure, Output};

use crate::MAX_ROWS;
use crate::digest::{Algorithm, Digest};
use crate::finding::{Findings, Level};
use crate::names::check_texts;
use crate::page::{Page, Value};
use crate::xml::{Writer, check_read, child_text, descendants, value};

/// The measured fuel to read an element that is in an object, an event, or an agent.
const UNITS_PER_ELEMENT: u64 = 1_300;

/// A set of PREMIS entities. Its texts are parts of the XML document.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Premis<'e> {
    /// The objects.
    pub objects: Vec<Object<'e>>,
    /// The events.
    pub events: Vec<Event<'e>>,
    /// The agents.
    pub agents: Vec<Agent<'e>>,
}

/// An identifier with its type, for example `UUID`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Identifier<'e> {
    /// The type of the identifier.
    pub kind: &'e str,
    /// The identifier.
    pub value: &'e str,
}

/// A file, a bitstream, a representation, or an intellectual entity.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Object<'e> {
    /// The category, for example `file`.
    pub category: &'e str,
    /// The identifiers.
    pub identifiers: Vec<Identifier<'e>>,
    /// The name of the file before the ingest.
    pub original_name: &'e str,
    /// The size in bytes.
    pub size: &'e str,
    /// The name of the file format.
    pub format: &'e str,
    /// The version of the file format.
    pub format_version: &'e str,
    /// The names of the digest algorithms and the digests.
    pub fixity: Vec<(&'e str, &'e str)>,
}

/// An event.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Event<'e> {
    /// The identifier.
    pub identifier: Identifier<'e>,
    /// The type, for example `ingestion` or `fixity check`.
    pub kind: &'e str,
    /// The date and the time.
    pub time: &'e str,
    /// The description of the event.
    pub detail: &'e str,
    /// The outcome, for example `success`.
    pub outcome: &'e str,
    /// The agents of the event.
    pub agents: Vec<Identifier<'e>>,
    /// The objects of the event.
    pub objects: Vec<Identifier<'e>>,
}

/// A person, an organization, or a program.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Agent<'e> {
    /// The identifier.
    pub identifier: Identifier<'e>,
    /// The name.
    pub name: &'e str,
    /// The type, for example `software`.
    pub kind: &'e str,
}

fn identifiers<'e>(element: &'e XmlElement, name: &str) -> Vec<Identifier<'e>> {
    let kind = format!("{name}Type");
    let text = format!("{name}Value");
    element
        .children_local(name)
        .map(|identifier| Identifier {
            kind: child_text(identifier, &kind),
            value: child_text(identifier, &text),
        })
        .collect()
}

fn identifier<'e>(element: &'e XmlElement, name: &str) -> Identifier<'e> {
    let found = identifiers(element, name);
    found.into_iter().next().unwrap_or_default()
}

/// The text of the first descendant of `element` with the name `name`.
fn deep_text<'e>(element: &'e XmlElement, name: &str) -> &'e str {
    let found = descendants(element, name);
    found
        .first()
        .map_or("", |element| crate::xml::plain_text(element))
}

impl<'e> Object<'e> {
    fn parse(element: &'e XmlElement) -> Object<'e> {
        let fixity = descendants(element, "fixity");
        Object {
            category: local(element.attr_local("type").unwrap_or_default()),
            identifiers: identifiers(element, "objectIdentifier"),
            original_name: child_text(element, "originalName"),
            size: deep_text(element, "size"),
            format: deep_text(element, "formatName"),
            format_version: deep_text(element, "formatVersion"),
            fixity: fixity
                .into_iter()
                .map(|fixity| {
                    (
                        child_text(fixity, "messageDigestAlgorithm"),
                        child_text(fixity, "messageDigest"),
                    )
                })
                .collect(),
        }
    }

    fn name(&self) -> &'e str {
        let first = self.identifiers.first().map_or("", |first| first.value);
        [first, self.original_name]
            .into_iter()
            .find(|name| !name.is_empty())
            .unwrap_or("Object")
    }
}

impl<'e> Event<'e> {
    fn parse(element: &'e XmlElement) -> Event<'e> {
        let detail = child_text(element, "eventDetail");
        Event {
            identifier: identifier(element, "eventIdentifier"),
            kind: child_text(element, "eventType"),
            time: child_text(element, "eventDateTime"),
            detail: if detail.is_empty() {
                deep_text(element, "eventDetail")
            } else {
                detail
            },
            outcome: deep_text(element, "eventOutcome"),
            agents: identifiers(element, "linkingAgentIdentifier"),
            objects: identifiers(element, "linkingObjectIdentifier"),
        }
    }

    fn name(&self) -> &'e str {
        [self.identifier.value, self.kind]
            .into_iter()
            .find(|name| !name.is_empty())
            .unwrap_or("Event")
    }
}

impl<'e> Agent<'e> {
    fn parse(element: &'e XmlElement) -> Agent<'e> {
        Agent {
            identifier: identifier(element, "agentIdentifier"),
            name: child_text(element, "agentName"),
            kind: child_text(element, "agentType"),
        }
    }
}

pub(super) fn check_digest(
    item: &str,
    algorithm: &str,
    digest: &str,
    findings: &mut Findings,
) -> Result<(), Failure> {
    check_texts(&[item, algorithm, digest])?;
    let Some(known) = Algorithm::from_name(algorithm) else {
        let text = match algorithm {
            "" => "The digest has no algorithm.".to_owned(),
            _ => concat(&["The plugin does not know the algorithm ", algorithm, "."]),
        };
        findings.add(Level::NotChecked, item, text);
        return Ok(());
    };
    if Digest::from_hex(digest).is_none_or(|digest| digest.0.len() != known.digest_len()) {
        findings.error(item, format!("The {} digest is not valid.", known.name()));
    }
    Ok(())
}

impl<'e> Premis<'e> {
    /// Reads the entities in `element`, which is the element `premis` or the
    /// metadata section of a METS document.
    ///
    /// # Errors
    ///
    /// [`Failure::Limit`] for more than [`MAX_ROWS`] entities, or when the host does not
    /// have the fuel to read them.
    pub fn parse(element: &'e XmlElement) -> Result<Premis<'e>, Failure> {
        // After a failure the run ends, so it uses no fuel to release the entities.
        let mut premis = Kept::new(Premis::default());
        premis.read(element)?;
        Ok(Kept::into_inner(premis))
    }

    /// Adds the entities in `element`.
    pub(super) fn read(&mut self, element: &'e XmlElement) -> Result<(), Failure> {
        for child in element.elements() {
            let name = child.name.local.as_str();
            if !matches!(name, "object" | "event" | "agent") {
                check_fuel(0)?;
                if name == "premis" {
                    self.read(child)?;
                }
                continue;
            }
            if self.len() >= MAX_ROWS {
                return Err(Failure::Limit);
            }
            check_read(child, UNITS_PER_ELEMENT)?;
            match name {
                "object" => push(&mut self.objects, Object::parse(child)),
                "event" => push(&mut self.events, Event::parse(child)),
                _ => push(&mut self.agents, Agent::parse(child)),
            }?;
        }
        Ok(())
    }

    fn len(&self) -> usize {
        self.objects.len() + self.events.len() + self.agents.len()
    }

    /// Checks the identifiers, the digests, and the links between the
    /// entities.
    ///
    /// # Errors
    ///
    /// [`Failure::Limit`] when the host does not have the fuel for the checks.
    pub fn check(&self) -> Result<Findings, Failure> {
        let mut findings = Findings::default();
        self.check_into(&mut findings)?;
        Ok(findings)
    }

    pub(super) fn check_into(&self, findings: &mut Findings) -> Result<(), Failure> {
        /// The start of `failure` and of `failed`.
        const FAILED: &str = "fail";
        const UNITS_PER_OBJECT: u64 = 20;
        check_fuel(self.objects.len() as u64 * UNITS_PER_OBJECT)?;
        let identifiers = self.objects.iter().map(|object| object.identifiers.len());
        // The sets have their full size from the start. A set that grows computes the
        // hash of each text again, and it cannot ask the host for this fuel.
        let mut objects = HashSet::with_capacity(identifiers.sum());
        for object in &self.objects {
            check_texts(&[object.name(), object.category])?;
            if object.identifiers.is_empty() {
                findings.error(object.name(), "The object has no identifier.");
            }
            for identifier in &object.identifiers {
                check_texts(&[identifier.value])?;
                if !objects.insert(identifier.value) {
                    findings.error(identifier.value, "Two objects have the same identifier.");
                }
            }
            if object.category == "file" && object.fixity.is_empty() {
                findings.warning(object.name(), "The file has no digest.");
            }
            for (algorithm, digest) in &object.fixity {
                check_digest(object.name(), algorithm, digest, findings)?;
            }
        }
        let mut agents = HashSet::with_capacity(self.agents.len());
        for agent in &self.agents {
            check_texts(&[agent.identifier.value])?;
            agents.insert(agent.identifier.value);
        }
        for event in &self.events {
            check_texts(&[event.name(), event.outcome])?;
            if event.time.is_empty() {
                findings.error(event.name(), "The event has no date.");
            }
            let start = event.outcome.get(..FAILED.len());
            if start.is_some_and(|start| start.eq_ignore_ascii_case(FAILED)) {
                findings.warning(event.name(), "The event did not succeed.");
            }
            for (links, known, kind) in [
                (&event.agents, &agents, "agent"),
                (&event.objects, &objects, "object"),
            ] {
                for link in links {
                    check_texts(&[event.name(), link.value])?;
                    if !known.contains(link.value) {
                        let text = concat(&[
                            "The file does not describe the ",
                            kind,
                            " ",
                            link.value,
                            ".",
                        ]);
                        findings.warning(event.name(), text);
                    }
                }
            }
        }
        Ok(())
    }

    pub(super) fn write_tables(&self, page: &mut Page<'_>) -> Result<(), Failure> {
        if !self.objects.is_empty() {
            page.heading(1, "Objects")?;
            let head = [
                "Object",
                "Category",
                "Original name",
                "Format",
                "Bytes",
                "Algorithm",
                "Digest",
            ];
            page.table_of(head, &self.objects, |object| {
                let (algorithm, digest) = object.fixity.first().copied().unwrap_or_default();
                [
                    Value::code(object.name()),
                    Value::text(object.category),
                    Value::text(object.original_name),
                    Value::text(concat(&[object.format, " ", object.format_version])),
                    Value::text(object.size),
                    Value::text(algorithm),
                    Value::code(digest),
                ]
            })?;
        }
        if !self.events.is_empty() {
            page.heading(1, "Events")?;
            let mut names = HashMap::with_capacity(self.agents.len());
            for agent in &self.agents {
                check_texts(&[agent.identifier.value])?;
                if !agent.name.is_empty() {
                    names.insert(agent.identifier.value, agent.name);
                }
            }
            let head = ["Time", "Event", "Outcome", "Detail", "Agents", "Objects"];
            page.table_of(head, &self.events, |event| {
                let agents = event.agents.iter().map(|link| link.value);
                let agents: Vec<&str> = agents
                    .map(|id| names.get(id).copied().unwrap_or(id))
                    .collect();
                let objects: Vec<&str> = event.objects.iter().map(|link| link.value).collect();
                [
                    Value::text(event.time),
                    Value::text(event.kind),
                    Value::text(event.outcome),
                    Value::text(event.detail),
                    Value::text(join(&agents, ", ")),
                    Value::text(join(&objects, ", ")),
                ]
            })?;
        }
        if !self.agents.is_empty() {
            page.heading(1, "Agents")?;
            page.table_of(["Agent", "Name", "Type"], &self.agents, |agent| {
                [
                    Value::code(agent.identifier.value),
                    Value::text(agent.name),
                    Value::text(agent.kind),
                ]
            })?;
        }
        Ok(())
    }

    /// Writes the entities as a PREMIS 3.0 document.
    pub fn to_xml(&self) -> String {
        let mut xml = Writer::new();
        xml.open(
            "premis:premis",
            &[
                ("xmlns:premis", NAMESPACE),
                ("xmlns:xsi", "http://www.w3.org/2001/XMLSchema-instance"),
                ("version", "3.0"),
            ],
        );
        for object in &self.objects {
            object.write(&mut xml);
        }
        for event in &self.events {
            event.write(&mut xml);
        }
        for agent in &self.agents {
            agent.write(&mut xml);
        }
        xml.finish()
    }
}

/// The namespace of PREMIS 3.
pub(super) const NAMESPACE: &str = "http://www.loc.gov/premis/v3";

fn write_identifier(xml: &mut Writer, names: [&'static str; 3], identifier: &Identifier<'_>) {
    let [name, kind, text] = names;
    xml.open(name, &[]);
    xml.text(kind, identifier.kind);
    xml.text(text, identifier.value);
    xml.close();
}

impl Object<'_> {
    pub(super) fn write(&self, xml: &mut Writer) {
        let category = match self.category {
            "" => String::new(),
            category => format!("premis:{category}"),
        };
        xml.open("premis:object", &[("xsi:type", &category)]);
        for identifier in &self.identifiers {
            write_identifier(
                xml,
                [
                    "premis:objectIdentifier",
                    "premis:objectIdentifierType",
                    "premis:objectIdentifierValue",
                ],
                identifier,
            );
        }
        if matches!(self.category, "file" | "bitstream") {
            xml.open("premis:objectCharacteristics", &[]);
            for (algorithm, digest) in &self.fixity {
                xml.open("premis:fixity", &[]);
                xml.text("premis:messageDigestAlgorithm", algorithm);
                xml.text("premis:messageDigest", digest);
                xml.close();
            }
            xml.text("premis:size", self.size);
            xml.open("premis:format", &[]);
            xml.open("premis:formatDesignation", &[]);
            // The schema needs a format name.
            xml.text(
                "premis:formatName",
                if self.format.is_empty() {
                    "unknown"
                } else {
                    self.format
                },
            );
            xml.text("premis:formatVersion", self.format_version);
            xml.close();
            xml.close();
            xml.close();
        }
        xml.text("premis:originalName", self.original_name);
        xml.close();
    }
}

impl Event<'_> {
    pub(super) fn write(&self, xml: &mut Writer) {
        xml.open("premis:event", &[]);
        write_identifier(
            xml,
            [
                "premis:eventIdentifier",
                "premis:eventIdentifierType",
                "premis:eventIdentifierValue",
            ],
            &self.identifier,
        );
        xml.text("premis:eventType", self.kind);
        xml.text("premis:eventDateTime", self.time);
        if !self.detail.is_empty() {
            xml.open("premis:eventDetailInformation", &[]);
            xml.text("premis:eventDetail", self.detail);
            xml.close();
        }
        if !self.outcome.is_empty() {
            xml.open("premis:eventOutcomeInformation", &[]);
            xml.text("premis:eventOutcome", self.outcome);
            xml.close();
        }
        for agent in &self.agents {
            write_identifier(
                xml,
                [
                    "premis:linkingAgentIdentifier",
                    "premis:linkingAgentIdentifierType",
                    "premis:linkingAgentIdentifierValue",
                ],
                agent,
            );
        }
        for object in &self.objects {
            write_identifier(
                xml,
                [
                    "premis:linkingObjectIdentifier",
                    "premis:linkingObjectIdentifierType",
                    "premis:linkingObjectIdentifierValue",
                ],
                object,
            );
        }
        xml.close();
    }
}

impl Agent<'_> {
    pub(super) fn write(&self, xml: &mut Writer) {
        xml.open("premis:agent", &[]);
        write_identifier(
            xml,
            [
                "premis:agentIdentifier",
                "premis:agentIdentifierType",
                "premis:agentIdentifierValue",
            ],
            &self.identifier,
        );
        xml.text("premis:agentName", self.name);
        xml.text("premis:agentType", self.kind);
        xml.close();
    }
}

pub(crate) fn write(root: &XmlElement, output: &mut Output) -> Result<(), Failure> {
    let premis = Kept::new(Premis::parse(root)?);
    if premis.len() == 0 {
        return Err(Failure::Malformed);
    }
    let mut page = Page::start(output, "PREMIS preservation metadata")?;
    page.facts([
        ("Version", Cell::text(value(root, "version"))),
        ("Objects", Cell::text(&premis.objects.len().to_string())),
        ("Events", Cell::text(&premis.events.len().to_string())),
        ("Agents", Cell::text(&premis.agents.len().to_string())),
    ])?;
    page.findings(&premis.check()?)?;
    premis.write_tables(&mut page)?;
    page.finish()
}
