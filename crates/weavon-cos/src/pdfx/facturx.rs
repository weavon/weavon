use crate::gather::Put as _;
use crate::map::CosSet;
use std::fmt;

use super::claims::PDFA_ID;
use super::report::{CheckFinding, CheckSeverity, Findings, Place, is_conforming};
use super::rules::rule_ids;
use super::xml::{Event, Grammar, QName, decode, read};
use super::xmp::Xmp;
use super::{dict_of, follow, list_of, show, text_of, value_of};
use crate::doc::CosDoc;
use crate::error::{CosError, CosResult, Result, skip_damage};
use crate::object::{Dict, Indirect, ObjRef, Object, StreamRef};

const CII: &str = "urn:un:unece:uncefact:data:standard:CrossIndustryInvoice:100";
const LEVELS: [&str; 6] = [
    "MINIMUM",
    "BASIC WL",
    "BASIC",
    "EN 16931",
    "EXTENDED",
    "XRECHNUNG",
];

struct Schema {
    namespace: &'static str,
    prefix: &'static str,
    files: &'static [&'static str],
}

const SCHEMAS: [Schema; 2] = [
    Schema {
        namespace: "urn:factur-x:pdfa:CrossIndustryDocument:invoice:1p0#",
        prefix: "fx",
        files: &["factur-x.xml", XRECHNUNG_FILE],
    },
    Schema {
        namespace: "urn:zugferd:pdfa:CrossIndustryDocument:invoice:1p0#",
        prefix: "zf",
        files: &["zugferd-invoice.xml"],
    },
];
const XRECHNUNG_FILE: &str = "xrechnung.xml";

rule_ids! {
    /// A rule of [`check_facturx`].
    FacturXRuleId {
        /// The file claims PDF/A-3.
        PdfA3 => "facturx.pdfa3",
        /// The file has one invoice file with a name of the standard.
        InvoiceFile => "facturx.invoice_file",
        /// The `/AF` array of the catalog has the invoice file.
        AssociatedFile => "facturx.associated_file",
        /// The `/EmbeddedFiles` name tree has the invoice file.
        EmbeddedFiles => "facturx.embedded_files",
        /// The file specification has the file name in `/F` and `/UF`.
        FileName => "facturx.file_name",
        /// The `/AFRelationship` value is `/Data`, `/Source` or
        /// `/Alternative`.
        Relationship => "facturx.relationship",
        /// The `/AFRelationship` value is the one for the invoice level.
        RelationshipForLevel => "facturx.relationship_for_level",
        /// The embedded file has the media type `text/xml`.
        MediaType => "facturx.media_type",
        /// The embedded file has a modification date.
        ModDate => "facturx.mod_date",
        /// The invoice is well-formed XML.
        InvoiceXml => "facturx.invoice_xml",
        /// The root element of the invoice is a UN/CEFACT Cross Industry
        /// Invoice.
        InvoiceRoot => "facturx.invoice_root",
        /// The XMP metadata is readable and has the properties of the
        /// extension schema.
        Metadata => "facturx.xmp",
        /// The document type in the XMP metadata is `INVOICE`.
        DocumentType => "facturx.xmp.document_type",
        /// The file name in the XMP metadata is the name of the invoice file.
        DocumentFileName => "facturx.xmp.document_file_name",
        /// The XMP metadata has the version of the standard.
        Version => "facturx.xmp.version",
        /// The conformance level in the XMP metadata is a level of the
        /// standard, and `XRECHNUNG` goes with `xrechnung.xml`.
        ConformanceLevel => "facturx.xmp.conformance_level",
    }
}

impl FacturXRuleId {
    /// Returns the severity of a finding of this rule.
    pub fn severity(self) -> CheckSeverity {
        match self {
            FacturXRuleId::ModDate
            | FacturXRuleId::RelationshipForLevel
            | FacturXRuleId::DocumentFileName
            | FacturXRuleId::Version => CheckSeverity::Warning,
            _ => CheckSeverity::Error,
        }
    }
}

/// One broken rule of a [`FacturXReport`].
pub type FacturXFinding = CheckFinding<FacturXRuleId>;

/// The result of [`check_facturx`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct FacturXReport {
    /// The name of the invoice file, when the document has one.
    pub file_name: Option<String>,
    /// The conformance level that the XMP metadata names.
    pub level: Option<String>,
    /// The broken rules.
    pub findings: Vec<FacturXFinding>,
}

impl FacturXReport {
    /// Returns `true` when no finding is an error.
    pub fn is_conforming(&self) -> bool {
        is_conforming(&self.findings)
    }
}

/// Checks how `doc` embeds a Factur-X or ZUGFeRD 2 invoice.
///
/// The rules come from clause 6 of the Factur-X 1.07.2 specification. The
/// check does not replace a PDF/A-3 validator, and it does not check the
/// invoice against its schema.
///
/// # Errors
///
/// [`CosError::Malformed`] when the document has no readable catalog,
/// [`CosError::Limit`] when the document passes a limit, and the errors of
/// the source.
pub fn check_facturx(doc: &CosDoc<'_>) -> CosResult<FacturXReport> {
    let mut check = Check {
        doc,
        findings: Findings::default(),
    };
    let catalog = doc.catalog()?;
    let xmp = match Xmp::of(doc, &catalog)? {
        Ok(xmp) => xmp,
        Err(reason) => {
            let place = Place::object(catalog.get_ref(b"Metadata"));
            let message = say!("the XMP metadata cannot be read ({})", reason);
            check.report(FacturXRuleId::Metadata, place, message);
            Xmp::default()
        }
    };
    if xmp.get(PDFA_ID, "part") != Some("3") {
        let message = cold!("the XMP metadata does not claim PDF/A-3");
        check.report(FacturXRuleId::PdfA3, Place::DOCUMENT, message);
    }
    let invoice = check.invoice(&catalog)?;
    let file_name = invoice.as_ref().map(|invoice| invoice.name.clone());
    let level = check.metadata(&xmp, file_name.as_deref());
    if let Some(invoice) = &invoice {
        check.relationship(invoice, level.as_deref())?;
        check.embedded_file(invoice)?;
    }
    Ok(FacturXReport {
        file_name,
        level,
        findings: check.findings.into_vec(),
    })
}

struct Check<'a, 's> {
    doc: &'a CosDoc<'s>,
    findings: Findings<FacturXRuleId>,
}

#[derive(Clone)]
struct Invoice {
    name: String,
    object: Option<ObjRef>,
    dict: Dict,
}

impl Check<'_, '_> {
    fn report(&mut self, rule: FacturXRuleId, place: Place, message: impl Into<String>) {
        self.report_inner(rule, place, message.into());
    }

    #[inline(never)]
    fn report_inner(&mut self, rule: FacturXRuleId, place: Place, message: String) {
        self.findings.add(rule, rule.severity(), place, message);
    }

    fn invoice(&mut self, catalog: &Dict) -> Result<Option<Invoice>> {
        let associated = self.invoices(&list_of(self.doc, catalog, b"AF")?)?;
        let embedded = self.invoices(&self.embedded_files(catalog)?)?;
        let Some(invoice) = associated.first().or(embedded.first()).cloned() else {
            let message = cold!("the file has no embedded invoice with a name of the standard");
            self.report(FacturXRuleId::InvoiceFile, Place::DOCUMENT, message);
            return Ok(None);
        };
        let place = Place::object(invoice.object);
        if associated.is_empty() {
            let message = cold!("the /AF array of the catalog does not have the invoice file");
            self.report(FacturXRuleId::AssociatedFile, place, message);
        }
        if embedded.is_empty() {
            let message = cold!("the /EmbeddedFiles name tree does not have the invoice file");
            self.report(FacturXRuleId::EmbeddedFiles, place, message);
        }
        if associated
            .iter()
            .chain(&embedded)
            .any(|other| other.object != invoice.object || other.dict != invoice.dict)
        {
            let message = cold!("the file has more than one invoice file");
            self.report(FacturXRuleId::InvoiceFile, place, message);
        }
        Ok(Some(invoice))
    }

    fn invoices(&self, files: &[Object]) -> Result<Vec<Invoice>> {
        let mut found = Vec::new();
        for file in files {
            let Some((object, Indirect::Object(Object::Dict(dict)))) =
                follow(self.doc, Some(file))?
            else {
                continue;
            };
            for key in [b"UF".as_slice(), b"F"] {
                if let Some(name) = text_of(self.doc, &dict, key)?
                    && SCHEMAS.iter().any(|schema| schema.files.contains(&&*name))
                {
                    found.put(Invoice { name, object, dict });
                    break;
                }
            }
        }
        Ok(found)
    }

    /// Walks the name tree (ISO 32000-1, 7.9.6).
    fn embedded_files(&self, catalog: &Dict) -> Result<Vec<Object>> {
        let mut files = Vec::new();
        let mut seen = CosSet::new();
        let names = dict_of(self.doc, catalog, b"Names")?.unwrap_or_default();
        let mut next: Vec<Object> = names.get(b"EmbeddedFiles").cloned().into_iter().collect();
        while let Some(node) = next.pop() {
            if node.as_reference().is_some_and(|node| !seen.insert(node)) {
                continue;
            }
            if let Some((_, Indirect::Object(Object::Dict(node)))) = follow(self.doc, Some(&node))?
            {
                next.extend(list_of(self.doc, &node, b"Kids")?);
                let pairs = list_of(self.doc, &node, b"Names")?;
                files.put_all(pairs.as_chunks().0.iter().map(|[_, file]| file.clone()));
            }
        }
        Ok(files)
    }

    #[inline(never)]
    fn metadata(&mut self, xmp: &Xmp, file_name: Option<&str>) -> Option<String> {
        let place = Place::DOCUMENT;
        let has = |schema: &&Schema| {
            ["DocumentType", "DocumentFileName", "ConformanceLevel"]
                .iter()
                .any(|property| xmp.get(schema.namespace, property).is_some())
        };
        let Some(schema) = SCHEMAS.iter().find(has) else {
            let message = cold!("the XMP metadata has no Factur-X or ZUGFeRD properties");
            self.report(FacturXRuleId::Metadata, place, message);
            return None;
        };
        let prefix = schema.prefix;
        let get = |property| xmp.get(schema.namespace, property);
        if get("DocumentType") != Some("INVOICE") {
            let message = say!("{}:DocumentType is not INVOICE", prefix);
            self.report(FacturXRuleId::DocumentType, place, message);
        }
        if get("Version").is_none_or(str::is_empty) {
            let message = say!("the XMP metadata has no {}:Version", prefix);
            self.report(FacturXRuleId::Version, place, message);
        }
        if let Some(file_name) = file_name
            && get("DocumentFileName") != Some(file_name)
        {
            let message = say!("{}:DocumentFileName is not {}", prefix, file_name);
            self.report(FacturXRuleId::DocumentFileName, place, message);
        }
        let level = get("ConformanceLevel");
        if !level.is_some_and(|level| LEVELS.contains(&level)) {
            let message = say!("{}:ConformanceLevel is not a level of the standard", prefix);
            self.report(FacturXRuleId::ConformanceLevel, place, message);
        } else if let Some(file_name) = file_name
            && (level == Some("XRECHNUNG")) != (file_name == XRECHNUNG_FILE)
        {
            let message = say!(
                "the level XRECHNUNG and the file {} go together",
                XRECHNUNG_FILE
            );
            self.report(FacturXRuleId::ConformanceLevel, place, message);
        }
        level.map(str::to_owned)
    }

    fn relationship(&mut self, invoice: &Invoice, level: Option<&str>) -> Result<()> {
        let place = Place::object(invoice.object);
        let value = value_of(self.doc, &invoice.dict, b"AFRelationship")?;
        let name = value.as_ref().and_then(Object::as_name);
        let Some(name) = name
            .map(|name| name.as_bytes())
            .filter(|name| matches!(*name, b"Data" | b"Source" | b"Alternative"))
        else {
            let message = cold!("/AFRelationship is not /Data, /Source or /Alternative");
            self.report(FacturXRuleId::Relationship, place, message);
            return Ok(());
        };
        // Factur-X 1.07.2, 6.2.2.
        let expected = match level {
            Some("MINIMUM" | "BASIC WL") => b"Data".as_slice(),
            Some("XRECHNUNG") => b"Alternative",
            _ => return Ok(()),
        };
        if name != expected {
            let message = say!(
                "/AFRelationship is {}, not {}, for the level {}",
                show(name),
                show(expected),
                level.unwrap_or_default()
            );
            self.report(FacturXRuleId::RelationshipForLevel, place, message);
        }
        Ok(())
    }

    fn embedded_file(&mut self, invoice: &Invoice) -> Result<()> {
        let place = Place::object(invoice.object);
        for key in [b"F".as_slice(), b"UF"] {
            if text_of(self.doc, &invoice.dict, key)?.as_ref() != Some(&invoice.name) {
                let message = say!("{} is not {}", show(key), invoice.name);
                self.report(FacturXRuleId::FileName, place, message);
            }
        }
        let files = dict_of(self.doc, &invoice.dict, b"EF")?.unwrap_or_default();
        let mut found = follow(self.doc, files.get(b"F"))?;
        if found.is_none() {
            found = follow(self.doc, files.get(b"UF"))?;
        }
        let Some((object, Indirect::Stream(stream))) = found else {
            let message = cold!("the file specification has no embedded file stream");
            self.report(FacturXRuleId::InvoiceFile, place, message);
            return Ok(());
        };
        let place = Place::object(object);
        let media_type = value_of(self.doc, &stream.dict, b"Subtype")?;
        if media_type
            .as_ref()
            .and_then(Object::as_name)
            .is_none_or(|name| name.as_bytes() != b"text/xml")
        {
            let message = cold!("the /Subtype of the embedded file is not text/xml");
            self.report(FacturXRuleId::MediaType, place, message);
        }
        let parameters = dict_of(self.doc, &stream.dict, b"Params")?.unwrap_or_default();
        if text_of(self.doc, &parameters, b"ModDate")?.is_none() {
            let message = cold!("the embedded file has no /ModDate in /Params");
            self.report(FacturXRuleId::ModDate, place, message);
        }
        self.invoice_xml(&stream, place)
    }

    fn invoice_xml(&mut self, stream: &StreamRef, place: Place) -> Result<()> {
        let Some(bytes) = skip_damage(self.doc.stream_data(stream))? else {
            let message = cold!("the data of the embedded file is damaged");
            self.report(FacturXRuleId::InvoiceXml, place, message);
            return Ok(());
        };
        let mut root: Option<QName> = None;
        let result = decode(&bytes).and_then(|text| {
            read(&text, Grammar::Document, self.doc.limits(), &mut |event| {
                if let Event::Open(name, ..) = event {
                    root.get_or_insert_with(|| name.clone());
                }
            })
        });
        if let Err(error) = result {
            let CosError::Malformed { reason, .. } = *error else {
                return Err(error);
            };
            let message = say!("the invoice is not well-formed XML ({})", reason);
            self.report(FacturXRuleId::InvoiceXml, place, message);
            return Ok(());
        }
        if !root.is_some_and(|root| root.is(CII, "CrossIndustryInvoice")) {
            let message = cold!("the root element of the invoice is not rsm:CrossIndustryInvoice");
            self.report(FacturXRuleId::InvoiceRoot, place, message);
        }
        Ok(())
    }
}
