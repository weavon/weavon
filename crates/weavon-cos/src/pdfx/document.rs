use super::xmp::Xmp;
use super::{
    Check, Generation, PdfXProfile, PdfXRuleId, Place, dict_of, follow, list_of, show, text_of,
    value_of,
};
use crate::error::Result;
use crate::header::Version;
use crate::object::{Dict, Object};

const PDFX_ID: &str = "http://www.npes.org/pdfx/ns/id/";
const DC: &str = "http://purl.org/dc/elements/1.1/";
const PDF: &str = "http://ns.adobe.com/pdf/1.3/";
const XMP: &str = "http://ns.adobe.com/xap/1.0/";

#[inline(never)]
pub(super) fn check(check: &mut Check<'_, '_>, catalog: &Dict) -> Result<()> {
    let doc = check.doc;
    let info = dict_of(doc, doc.trailer(), b"Info")?.unwrap_or_default();
    let xmp = match Xmp::of(doc, catalog)? {
        Ok(xmp) => xmp,
        Err(reason) => {
            let place = Place::object(catalog.get_ref(b"Metadata"));
            let message = say!("the XMP metadata cannot be read ({})", reason);
            check.report(PdfXRuleId::Unreadable, place, message);
            Xmp::default()
        }
    };
    version(check, catalog)?;
    let mut id_strings = 0;
    for item in list_of(doc, doc.trailer(), b"ID")? {
        if let Some((_, found)) = follow(doc, Some(&item))? {
            id_strings += usize::from(found.as_object().and_then(Object::as_string).is_some());
        }
    }
    if id_strings != 2 {
        let message = cold!("the trailer has no /ID with two strings");
        check.report(PdfXRuleId::FileId, Place::DOCUMENT, message);
    }
    identification(check, &info, &xmp)?;
    metadata(check, &info, &xmp)?;
    trapped(check, &info, &xmp)?;
    viewer_preferences(check, catalog)?;
    interactive_form(check, catalog)?;
    optional_content(check, catalog)
}

#[inline(never)]
fn version(check: &mut Check<'_, '_>, catalog: &Dict) -> Result<()> {
    let header = check.doc.version();
    let version = match value_of(check.doc, catalog, b"Version")? {
        Some(Object::Name(name)) => {
            let text = [b"%PDF-", name.as_bytes()].concat();
            Version::from_header(&text).map_or(header, |version| version.max(header))
        }
        _ => header,
    };
    let base = match check.profile.generation() {
        // The version of the file has no effect on PDF/X-1a and PDF/X-3
        // conformance (NPES application notes, version 4).
        Generation::Opaque => return Ok(()),
        Generation::Live => Version { major: 1, minor: 6 },
        Generation::Interactive => Version { major: 2, minor: 0 },
    };
    let fits = if check.profile == PdfXProfile::X4 {
        version <= base
    } else {
        version == base
    };
    if !fits {
        let message = say!(
            "the file has PDF version {}, and {} is based on PDF {}",
            version,
            check.profile,
            base
        );
        check.report(PdfXRuleId::PdfVersion, Place::DOCUMENT, message);
    }
    Ok(())
}

#[inline(never)]
fn identification(check: &mut Check<'_, '_>, info: &Dict, xmp: &Xmp) -> Result<()> {
    let from_info = |key| text_of(check.doc, info, key);
    let (place, found) = if check.profile.is_opaque() {
        ("the information dictionary", from_info(b"GTS_PDFXVersion")?)
    } else {
        let found = xmp.get(PDFX_ID, "GTS_PDFXVersion").map(str::to_owned);
        ("the XMP metadata", found)
    };
    let conformance = from_info(b"GTS_PDFXConformance")?;
    let expected = check.profile.version_key();
    if found.as_deref() != Some(expected) {
        let message = match found {
            Some(found) => format!("GTS_PDFXVersion in {place} is {found:?}, not {expected:?}"),
            None => format!("{place} has no GTS_PDFXVersion, which must be {expected:?}"),
        };
        check.report(PdfXRuleId::Identification, Place::DOCUMENT, message);
    }
    if check.profile == PdfXProfile::X1a2001 && conformance.as_deref() != Some("PDF/X-1a:2001") {
        let message =
            cold!("GTS_PDFXConformance in the information dictionary is not \"PDF/X-1a:2001\"");
        check.report(PdfXRuleId::Identification, Place::DOCUMENT, message);
    }
    Ok(())
}

#[inline(never)]
fn metadata(check: &mut Check<'_, '_>, info: &Dict, xmp: &Xmp) -> Result<()> {
    let properties = [
        (b"Title".as_slice(), DC, "title"),
        (b"CreationDate", XMP, "CreateDate"),
        (b"ModDate", XMP, "ModifyDate"),
        (b"Creator", XMP, "CreatorTool"),
    ];
    let reads_xmp = !check.profile.is_opaque();
    let count = if reads_xmp { 4 } else { 3 };
    for (key, namespace, local) in &properties[..count] {
        let is_set = text_of(check.doc, info, key)?.is_some_and(|text| !text.trim().is_empty());
        let in_xmp = reads_xmp
            && xmp
                .get(namespace, local)
                .is_some_and(|text| !text.is_empty());
        if !is_set && !in_xmp {
            let message = say!("the metadata has no {}", show(key));
            check.report(PdfXRuleId::Metadata, Place::DOCUMENT, message);
        }
    }
    Ok(())
}

fn trapped(check: &mut Check<'_, '_>, info: &Dict, xmp: &Xmp) -> Result<()> {
    let in_info = value_of(check.doc, info, b"Trapped")?;
    let in_xmp = xmp
        .get(PDF, "Trapped")
        .filter(|_| !check.profile.is_opaque());
    let is_stated = |value: &[u8]| matches!(value, b"True" | b"False");
    let info_ok = match &in_info {
        Some(Object::Name(name)) => is_stated(name.as_bytes()),
        Some(_) => false,
        None => true,
    };
    let xmp_ok = in_xmp.is_none_or(|value| is_stated(value.as_bytes()));
    if in_info.is_none() && in_xmp.is_none() {
        let message = cold!("the metadata has no /Trapped entry");
        check.report(PdfXRuleId::Trapped, Place::DOCUMENT, message);
    } else if !info_ok || !xmp_ok {
        let message = cold!("the /Trapped value is not the name /True or /False");
        check.report(PdfXRuleId::Trapped, Place::DOCUMENT, message);
    }
    Ok(())
}

#[inline(never)]
fn viewer_preferences(check: &mut Check<'_, '_>, catalog: &Dict) -> Result<()> {
    let Some(preferences) = dict_of(check.doc, catalog, b"ViewerPreferences")? else {
        return Ok(());
    };
    for key in [
        b"ViewArea".as_slice(),
        b"ViewClip",
        b"PrintArea",
        b"PrintClip",
    ] {
        if let Some(Object::Name(name)) = value_of(check.doc, &preferences, key)?
            && !matches!(name.as_bytes(), b"MediaBox" | b"BleedBox")
        {
            let message = say!(
                "the viewer preference {} is {}, not /MediaBox or /BleedBox",
                show(key),
                show(name.as_bytes())
            );
            check.report(PdfXRuleId::ViewerPreferences, Place::DOCUMENT, message);
        }
    }
    Ok(())
}

#[inline(never)]
fn interactive_form(check: &mut Check<'_, '_>, catalog: &Dict) -> Result<()> {
    let Some(form) = dict_of(check.doc, catalog, b"AcroForm")? else {
        return Ok(());
    };
    let place = Place::object(catalog.get_ref(b"AcroForm"));
    if follow(check.doc, form.get(b"XFA"))?.is_some() {
        check.report(PdfXRuleId::InteractiveForm, place, "the form has XFA data");
    }
    if check.profile.generation() != Generation::Interactive
        && !list_of(check.doc, &form, b"Fields")?.is_empty()
    {
        check.report(
            PdfXRuleId::InteractiveForm,
            place,
            "the file has form fields",
        );
    }
    Ok(())
}

#[inline(never)]
fn optional_content(check: &mut Check<'_, '_>, catalog: &Dict) -> Result<()> {
    let Some(properties) = dict_of(check.doc, catalog, b"OCProperties")? else {
        return Ok(());
    };
    let place = Place::object(catalog.get_ref(b"OCProperties"));
    let rule = PdfXRuleId::OptionalContent;
    if check.profile.is_opaque() {
        let message = say!(
            "the file has layers, which {} does not permit",
            check.profile
        );
        check.report(rule, place, message);
        return Ok(());
    }
    if !matches!(
        value_of(check.doc, &properties, b"OCGs")?,
        Some(Object::Array(_))
    ) {
        check.report(rule, place, cold!("/OCProperties has no /OCGs array"));
    }
    let Some(default) = dict_of(check.doc, &properties, b"D")? else {
        check.report(
            rule,
            place,
            cold!("/OCProperties has no default configuration /D"),
        );
        return Ok(());
    };
    // The default is `ON` (ISO 32000-1, Table 101).
    if let Some(state) = value_of(check.doc, &default, b"BaseState")?
        && state.as_name().is_none_or(|name| name.as_bytes() != b"ON")
    {
        let message = cold!("the /BaseState of the default configuration is not /ON");
        check.report(rule, place, message);
    }
    Ok(())
}
