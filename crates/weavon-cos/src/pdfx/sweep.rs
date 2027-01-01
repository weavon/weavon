//! A rule here applies to an object even when no page shows it.

use super::{Check, Generation, PdfXRuleId, Place, follow, list_of, show, value_of};
use crate::error::{Result, skip_damage};
use crate::gather::{Gather as _, one};
use crate::map::CosSet;
use crate::object::{Dict, Indirect, ObjRef, Object, StreamRef};
use crate::syntax::is_one_of;

/// The action types of ISO 32000-2, Table 201.
fn actions() -> &'static str {
    cold!(
        "GoTo GoToR GoToE GoToDp Launch Thread URI Sound Movie Hide Named SubmitForm ResetForm ImportData SetOCGState Rendition Trans GoTo3DView JavaScript RichMediaExecute"
    )
}

/// PDF/X-6 does not permit these actions (APTech application notes for
/// PDF/X-6, 3.5).
fn actions_that_change_a_page() -> &'static str {
    cold!("Movie Hide ResetForm ImportData SetOCGState Rendition GoTo3DView RichMediaExecute")
}

#[inline(never)]
pub(super) fn check(check: &mut Check<'_, '_>) -> Result<()> {
    let mut seen = CosSet::new();
    let trailer = check.doc.trailer();
    let mut next: Vec<ObjRef> = [b"Root".as_slice(), b"Info"]
        .iter()
        .filter_map(|key| trailer.get_ref(key))
        .gather();
    while let Some(r) = next.pop() {
        if !seen.insert(r) {
            continue;
        }
        let place = Place::object(Some(r));
        match skip_damage(check.doc.load_object(r))? {
            Some(Indirect::Object(object)) => value(check, &object, place, &mut next)?,
            Some(Indirect::Stream(found)) => {
                stream(check, &found, place)?;
                dict(check, &found.dict, place, &mut next)?;
            }
            None => check.report(PdfXRuleId::Unreadable, place, "the object is damaged"),
        }
    }
    Ok(())
}

fn value(
    check: &mut Check<'_, '_>,
    object: &Object,
    place: Place,
    next: &mut Vec<ObjRef>,
) -> Result<()> {
    match object {
        Object::Ref(r) => next.push(*r),
        Object::Array(items) => {
            for item in items {
                value(check, item, place, next)?;
            }
        }
        Object::Dict(found) => dict(check, found, place, next)?,
        _ => {}
    }
    Ok(())
}

fn dict(
    check: &mut Check<'_, '_>,
    dict: &Dict,
    place: Place,
    next: &mut Vec<ObjRef>,
) -> Result<()> {
    if let Some(name) = dict.get_name(b"S").map(|name| name.as_bytes())
        && is_one_of(name, actions())
        && !is_structure_element(dict)
    {
        action(check, name, place);
    }
    if check.profile.is_opaque() && dict.get(b"EF").is_some() {
        let message = say!("{} does not permit an embedded file", check.profile);
        check.report(PdfXRuleId::EmbeddedFile, place, message);
    }
    for (_, item) in dict.iter() {
        value(check, item, place, next)?;
    }
    Ok(())
}

/// A document can give a structure type the name of an action. `/P` is
/// required, and `/Type` is not (ISO 32000-1, Table 323).
fn is_structure_element(dict: &Dict) -> bool {
    dict.get(b"P").is_some() && dict.get(b"JS").is_none() && !dict.has_name(b"Type", b"Action")
}

fn action(check: &mut Check<'_, '_>, name: &[u8], place: Place) {
    if name == b"JavaScript" {
        let message = cold!("the file has a JavaScript action");
        check.report(PdfXRuleId::JavaScript, place, message);
    } else if check.profile.generation() != Generation::Interactive
        || is_one_of(name, actions_that_change_a_page())
    {
        let message = say!(
            "{} does not permit the action {}",
            check.profile,
            show(name)
        );
        check.report(PdfXRuleId::Action, place, message);
    }
}

#[inline(never)]
fn stream(check: &mut Check<'_, '_>, stream: &StreamRef, place: Place) -> Result<()> {
    let doc = check.doc;
    let dict = &stream.dict;
    let filters = match value_of(doc, dict, b"Filter")? {
        Some(filter @ Object::Name(_)) => one(filter),
        Some(Object::Array(items)) => items,
        _ => Vec::new(),
    };
    for filter in &filters {
        if let Some((_, Indirect::Object(Object::Name(name)))) = follow(doc, Some(filter))? {
            self::filter(check, name.as_bytes(), place);
        }
    }
    if dict.get(b"F").is_some() {
        let message = cold!("the stream takes its data from an external file");
        check.report(PdfXRuleId::ExternalContent, place, message);
    }
    if dict.has_name(b"Subtype", b"PS")
        || dict.has_name(b"Subtype2", b"PS")
        || (dict.has_name(b"Subtype", b"Form") && dict.get(b"PS").is_some())
    {
        let message = cold!("the file has a PostScript XObject");
        check.report(PdfXRuleId::PostScript, place, message);
    }
    if dict.get(b"OPI").is_some() {
        let message = cold!("the object has an OPI link to an external image");
        check.report(PdfXRuleId::ExternalContent, place, message);
    }
    if dict.has_name(b"Subtype", b"Form") && dict.get(b"Ref").is_some() {
        let message = cold!("the form refers to a page of another file");
        check.report(PdfXRuleId::ExternalContent, place, message);
    }
    for alternate in list_of(doc, dict, b"Alternates")? {
        if let Some((_, Indirect::Object(Object::Dict(alternate)))) = follow(doc, Some(&alternate))?
            && value_of(doc, &alternate, b"DefaultForPrinting")? == Some(Object::Bool(true))
        {
            let message = cold!("an alternate image replaces the base image in print");
            check.report(PdfXRuleId::AlternateImage, place, message);
        }
    }
    Ok(())
}

pub(super) fn filter(check: &mut Check<'_, '_>, name: &[u8], place: Place) {
    let rule = match name {
        b"LZWDecode" | b"LZW" => PdfXRuleId::LzwFilter,
        b"JBIG2Decode" if check.profile.is_opaque() => PdfXRuleId::Jbig2Filter,
        b"JPXDecode" if check.profile.is_opaque() => PdfXRuleId::JpxFilter,
        _ => return,
    };
    let message = say!(
        "{} does not permit the filter {}",
        check.profile,
        show(name)
    );
    check.report(rule, place, message);
}
