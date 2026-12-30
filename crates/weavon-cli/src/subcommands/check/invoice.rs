use super::{Arg, Args, Detail, FailOn, Report, Result, publish, refusal, render_with_details};
use crate::companion::{
    self,
    pdf::{Stages, digest, grant},
};
use std::path::{Path, PathBuf};
use weavon::{
    Diagnostic, DiagnosticFormat, Severity, SourceMap,
    ast::json::{JsonTape, JsonValue, JsonWriter},
    byte_source::SliceSource,
};
use weavon_companion_ipc::{
    CompanionHost, Digest32, Fuel, Request,
    protocol::{JobMeta, Operation, Peer},
    records::{self, InvoiceDescriptor, InvoiceMeta, RecordLimits},
    schema::InvoicePolicy,
};
use weavon_cos::{CosDoc, CosLimits, Indirect, Object, Xmp};

const STALE: &str = "E_FOR_UPSTREAM_MISMATCH";
const UNSAFE: &str = "E_XML_UNSAFE";
const PROFILE: &str = "FX-PROFILE-MISMATCH";
const PDF_HEADER_WINDOW: u64 = 1024;
const INVOICE_FILES: [&str; 4] = [
    "factur-x.xml",
    "xrechnung.xml",
    "zugferd-invoice.xml",
    "ZUGFeRD-invoice.xml",
];
const INVOICE_XMP_NAMESPACES: [&str; 5] = [
    "urn:factur-x:pdfa:CrossIndustryDocument:invoice:1p0#",
    "urn:zugferd:pdfa:CrossIndustryDocument:invoice:1p0#",
    "urn:zugferd:pdfa:CrossIndustryDocument:invoice:2p0#",
    "urn:ferd:pdfa:CrossIndustryDocument:invoice:1p0#",
    "urn:zugferd:pdfa:CrossIndustryDocument:invoice:2p1#",
];

fn closure_path(sha: Digest32) -> PathBuf {
    crate::pack_loader::packs_dir()
        .join("destinations")
        .join(sha.to_string())
}

fn read_closure(path: &Path, descriptor: InvoiceDescriptor<'_>) -> Option<Vec<u8>> {
    let size = descriptor.declared_closure_bytes as usize;
    let bytes = weavon::read_regular_nofollow_file(path, Some(size)).ok()?;
    (bytes.len() == size).then_some(bytes)
}

fn meta(descriptor: InvoiceDescriptor<'_>) -> InvoiceMeta<'_> {
    InvoiceMeta {
        scenario: descriptor.scenario,
        closure_sha256: descriptor.closure_sha256,
        closure_bytes: descriptor.declared_closure_bytes,
    }
}

pub(crate) fn import(folder: &Path) -> Result<i32> {
    let missing = || companion::missing(Peer::Press, "");
    let signed = companion::host(Peer::Press)?
        .invoice()
        .map_err(|_| missing())?;
    let stale = || {
        crate::app_err(
            "E_FOR_UPSTREAM_MISMATCH. Give a local closure.bin matching the signed scenario.",
        )
    };
    let descriptor = signed.invoice().map_err(|_| stale())?;
    let closure = read_closure(&folder.join("closure.bin"), descriptor).ok_or_else(stale)?;
    let limits = RecordLimits {
        max_suffix: closure.len(),
        max_record: closure.len(),
    };
    let verified = records::verify_invoice_xml(
        &closure,
        meta(descriptor),
        descriptor,
        limits,
        &mut Fuel::new(512 << 20, 1 << 30, 64),
    )
    .map_err(|_| stale())?;
    let policy = signed.invoice_policy.as_ref().ok_or_else(stale)?;
    if policy
        .members
        .iter()
        .any(|name| verified.member(name).is_none())
    {
        return Err(stale());
    }
    let path = closure_path(descriptor.closure_sha256);
    super::super::document::write_regular_output(
        Some(path.to_str().ok_or_else(stale)?),
        &closure,
        "invoice closure",
    )?;
    Ok(0)
}

struct Invoice {
    xml: Vec<u8>,
    xmp: Option<Digest32>,
    profile_mismatch: bool,
}

fn read_input(path: &Path) -> std::io::Result<Option<Vec<u8>>> {
    use std::io::Read;
    let mut file = weavon::open_regular_nofollow(path)?;
    let mut bytes = Vec::new();
    file.by_ref()
        .take(PDF_HEADER_WINDOW)
        .read_to_end(&mut bytes)?;
    let limit = if crate::companion::pdf::is_pdf_bytes(&bytes) {
        records::MAX_PDF_BODY
    } else {
        records::MAX_XML
    };
    if file.metadata()?.len() > limit {
        return Ok(None);
    }
    file.take(limit + 1 - bytes.len() as u64)
        .read_to_end(&mut bytes)?;
    Ok((bytes.len() as u64 <= limit).then_some(bytes))
}

fn embedded(bytes: &[u8], profile: &str) -> Option<Invoice> {
    let source = SliceSource(bytes);
    let limits = CosLimits {
        max_decoded_len: records::MAX_XML,
        ..CosLimits::default()
    };
    let max_ref_depth = limits.max_ref_depth;
    let doc = CosDoc::open(&source, limits).ok()?;
    let Indirect::Object(Object::Dict(catalog)) = doc.get_object(doc.root()?).ok()? else {
        return None;
    };
    let Indirect::Object(Object::Array(files)) = doc.resolve(catalog.get(b"AF")?).ok()? else {
        return None;
    };
    let resolve_holder = |object: &Object| -> Option<(Option<weavon_cos::ObjRef>, Indirect)> {
        let Object::Ref(mut current) = *object else {
            return Some((None, Indirect::Object(object.clone())));
        };
        let mut seen = Vec::new();
        loop {
            if seen.contains(&current) || seen.len() == max_ref_depth {
                return None;
            }
            seen.push(current);
            match doc.get_object(current).ok()? {
                Indirect::Object(Object::Ref(next)) => current = next,
                found => return Some((Some(current), found)),
            }
        }
    };
    let mut specs = files.iter().filter_map(|file| {
        let (holder, Indirect::Object(Object::Dict(spec))) = resolve_holder(file)? else {
            return None;
        };
        let is_invoice = [b"UF".as_slice(), b"F"].into_iter().any(|key| {
            spec.get(key)
                .and_then(|value| doc.resolve(value).ok())
                .and_then(|obj| match obj {
                    Indirect::Object(Object::String(text)) => Some(text.to_text()),
                    _ => None,
                })
                .is_some_and(|name| INVOICE_FILES.contains(&name.as_str()))
        });
        is_invoice.then_some((holder, spec))
    });
    let (holder, spec) = specs.next()?;
    if specs.any(|(other_holder, other_spec)| other_holder != holder || other_spec != spec) {
        return None;
    }
    let Indirect::Object(Object::Dict(ef)) = doc.resolve(spec.get(b"EF")?).ok()? else {
        return None;
    };
    let stream = |object| {
        let Indirect::Stream(stream) = doc.resolve(object).ok()? else {
            return None;
        };
        doc.decode_stream(&stream).ok()
    };
    let xml = stream(ef.get(b"UF").or_else(|| ef.get(b"F"))?)?;
    let packet = stream(catalog.get(b"Metadata")?)?;
    let xmp = Xmp::parse(std::str::from_utf8(&packet).ok()?, &CosLimits::default()).ok()?;
    let mut levels = INVOICE_XMP_NAMESPACES
        .into_iter()
        .filter_map(|uri| xmp.get(uri, "ConformanceLevel"));
    let profile_mismatch = levels.next() != Some(profile) || levels.next().is_some();
    Some(Invoice {
        xml,
        xmp: Some(digest(&packet)),
        profile_mismatch,
    })
}

fn text<'a>(value: JsonValue<'a>, field: &str) -> Option<&'a str> {
    value.lookup(field)?.as_str()
}

fn findings(
    response: &[u8],
    policy: &InvoicePolicy,
    xml: Digest32,
) -> Option<(Vec<Diagnostic>, i32)> {
    let signed = JsonTape::parse_with_max_values(policy.descriptor.as_bytes(), 4096).ok()?;
    let expected = signed.root();
    let reply = JsonTape::parse_with_max_values(response, 1 << 20).ok()?;
    let mut rows = reply.root().lookup("findings")?.as_array()?;
    let report = rows.next()?;
    if rows.next().is_some() {
        return None;
    }
    let disposition = text(report, "disposition")?;
    if disposition == "incomplete" {
        return Some((vec![incomplete(text(report, "code")? == UNSAFE)], 2));
    }
    for key in [
        "scenario",
        "edition",
        "syntax",
        "profile",
        "published",
        "applies_from",
        "policy_date",
        "closure_sha256",
        "engine_build",
    ] {
        if text(report, key)? != text(expected, key)? {
            return None;
        }
    }
    if text(report, "policy")? != "applicable"
        || text(report, "xml_sha256")? != xml.to_string()
        || text(report, "outer_sha256")? != xml.to_string()
        || !report.lookup("xmp_sha256")?.is_null()
    {
        return None;
    }
    let stages = report.lookup("stages")?;
    if stages.len() != policy.members.len() {
        return None;
    }
    let mut failed = false;
    for (actual, wanted) in stages.as_array()?.zip(expected.lookup("stages")?.items()) {
        if text(actual, "member")? != text(wanted, "member")?
            || actual.lookup("phase")?.as_str() != text(wanted, "phase")
        {
            return None;
        }
        match text(actual, "outcome")? {
            "Passed" => {}
            "Failed" => failed = true,
            "PrerequisiteFailed" if failed => {}
            _ => return None,
        }
    }
    let mut diagnostics = Vec::new();
    for (group, level) in [
        ("errors", Severity::Error),
        ("warnings", Severity::Warning),
        ("info", Severity::Info),
    ] {
        for row in report.lookup(group)?.as_array()? {
            if row.lookup("stage")?.as_u64()? >= stages.len() as u64 {
                return None;
            }
            let rule = text(row, "rule")?;
            let location = text(row, "location")?;
            if rule.is_empty() || rule.chars().chain(location.chars()).any(char::is_control) {
                return None;
            }
            if policy.profile == "XRECHNUNG"
                && text(expected, "syntax")? == "CiiD16B"
                && match rule {
                    "CII-SR-465" | "CII-SR-466" => level != Severity::Error,
                    "CII-SR-475" | "CII-SR-476" => level != Severity::Info,
                    _ => false,
                }
            {
                return None;
            }
            diagnostics.push(Diagnostic::new(
                rule,
                level,
                format!("{rule} at {location}."),
            ));
        }
    }
    let rejects = diagnostics.iter().any(|d| d.severity == Severity::Error);
    if (failed && !rejects) || disposition != if rejects { "rejected" } else { "accepted" } {
        return None;
    }
    Some((diagnostics, i32::from(rejects)))
}

fn incomplete(unsafe_xml: bool) -> Diagnostic {
    if unsafe_xml {
        Diagnostic::error(
            UNSAFE,
            "The XML requests unsafe resolution or exceeds 16 MiB.",
        )
    } else {
        Diagnostic::error(
            STALE,
            "The invoice, rules or result do not match the signed scenario.",
        )
    }
}

fn report(diagnostics: Vec<Diagnostic>) -> Report {
    Report {
        diagnostics: Some((diagnostics, SourceMap::new())),
        loss: None,
    }
}

pub(super) fn check(arguments: &[String], structured: bool) -> Result<i32> {
    let mut args = Args::new("check invoice", arguments);
    let (mut source, mut scenario, mut closure) = (None, None, None);
    let mut format = if structured {
        DiagnosticFormat::Json
    } else {
        DiagnosticFormat::Human
    };
    let mut sandbox = false;
    while let Some(arg) = args.next_arg() {
        match arg {
            Arg::Positional(path) if source.is_none() => source = Some(path),
            Arg::Positional(path) => return Err(args.extra(path)),
            Arg::Option(name) => match name {
                "--for" if scenario.is_none() => scenario = Some(args.text()?),
                "--closure" if closure.is_none() => closure = Some(Path::new(args.text()?)),
                "--sandbox" => {
                    args.flag()?;
                    sandbox = true;
                }
                "--format" | "--diagnostics" => {
                    format = DiagnosticFormat::parse(args.text()?)
                        .ok_or_else(|| opt_err!("Give a valid format."))?;
                }
                _ => return Err(args.unknown()),
            },
        }
    }
    let path = Path::new(source.ok_or_else(|| opt_err!("Give an invoice file."))?);
    let refuse = || {
        let (status, text) = refusal(
            &companion::missing(Peer::Press, "invoice.xml. "),
            Vec::new(),
            SourceMap::new(),
            format,
        )?;
        publish(format, status, &text)
    };
    if sandbox {
        return refuse();
    }
    let Ok(host) = companion::host(Peer::Press) else {
        return refuse();
    };
    let Ok(signed) = host.invoice() else {
        return refuse();
    };
    let fail = |unsafe_xml| {
        report(vec![incomplete(unsafe_xml)]).write(format, FailOn::ERROR)?;
        Ok(2)
    };
    let (Ok(descriptor), Some(policy)) = (signed.invoice(), signed.invoice_policy.as_ref()) else {
        return fail(false);
    };
    if !policy.applicable || scenario.is_some_and(|s| s != descriptor.scenario) {
        return fail(false);
    }
    let stored = closure_path(descriptor.closure_sha256);
    let Some(suffix) = read_closure(closure.unwrap_or(&stored), descriptor) else {
        return fail(false);
    };
    let Some(input) = read_input(path)
        .map_err(|error| crate::io_error(&path.to_string_lossy(), "readFile", &error))?
    else {
        return fail(true);
    };
    let outer = digest(&input);
    let invoice = if crate::companion::pdf::is_pdf_bytes(&input) {
        let parsed = Stages::scope(false, |stages| {
            stages.require(&SliceSource(&input))?;
            Ok::<_, crate::BoxError>(embedded(&input, &policy.profile))
        });
        match parsed {
            Ok(Some(invoice)) => invoice,
            Err(error)
                if matches!(
                    error.native_code(),
                    "E_COMPANION_MISSING" | "E_PACK_ROOT_MISSING"
                ) =>
            {
                let (status, text) = refusal(&error, Vec::new(), SourceMap::new(), format)?;
                return publish(format, status, &text);
            }
            _ => return fail(false),
        }
    } else {
        Invoice {
            xml: input,
            xmp: None,
            profile_mismatch: false,
        }
    };
    let mut body = invoice.xml;
    if body.is_empty() || body.len() as u64 > records::MAX_XML {
        return fail(true);
    }
    let xml = digest(&body);
    body.extend_from_slice(&suffix);
    let mut grant = grant(Operation::InvoiceXml);
    grant.bytes = descriptor
        .body_grant(grant.bytes)
        .map_err(|_| crate::app_err(STALE))?;
    let request = Request {
        meta: JobMeta::InvoiceXml(meta(descriptor)),
        body: &body,
        grant,
    };
    let Ok(reply) = host.call(request) else {
        return fail(false);
    };
    let Some((mut diagnostics, mut status)) = findings(&reply, policy, xml) else {
        return fail(false);
    };
    if invoice.profile_mismatch && !diagnostics.iter().any(|d| d.code == PROFILE) {
        diagnostics.push(Diagnostic::error(
            PROFILE,
            "The XMP profile disagrees with the invoice profile.",
        ));
        status = status.max(1);
    }
    if !matches!(read_input(path), Ok(Some(now)) if digest(&now) == outer) {
        diagnostics.push(incomplete(false));
        status = 2;
    }
    let mut json = JsonWriter::new();
    json.object(|out| {
        out.field_str("outer_sha256", &outer.to_string())
            .field_str("xml_sha256", &xml.to_string())
            .field_str(
                "descriptor_sha256",
                &digest(policy.descriptor.as_bytes()).to_string(),
            )
            .field_str("closure_sha256", &descriptor.closure_sha256.to_string());
        if let Some(value) = invoice.xmp {
            out.field_str("xmp_sha256", &value.to_string());
        }
    });
    let detail = Detail {
        name: "invoice",
        json: json.into_string(),
        text: format!("Checked {}.\n", descriptor.scenario),
    };
    let text = render_with_details(
        &[detail],
        &report(diagnostics),
        format,
        &["invoice"],
        structured,
    );
    publish(format, status, &text)
}
