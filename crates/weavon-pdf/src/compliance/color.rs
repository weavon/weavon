use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum IccColorSpace {
    Rgb,
    Cmyk,
    Gray,
}

impl IccColorSpace {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Rgb => "RGB",
            Self::Cmyk => "CMYK",
            Self::Gray => "GRAY",
        }
    }

    pub(super) fn expected_components(self) -> i64 {
        match self {
            Self::Rgb => 3,
            Self::Cmyk => 4,
            Self::Gray => 1,
        }
    }
}

/// Validates an uncompressed ICC profile header (ISO 15076-1 / ICC.1) and optional `/N` entry.
#[inline(never)]
pub(super) fn validate_icc_profile(
    decoded: &[u8],
    stream_dict: &Dict,
    doc: &mut Document<'_>,
) -> std::result::Result<IccColorSpace, String> {
    if decoded.len() < 128 {
        return Err(say!(
            "ICC profile is too short ({} bytes; minimum ICC header is 128 bytes)",
            decoded.len()
        ));
    }
    let declared_size =
        u32::from_be_bytes([decoded[0], decoded[1], decoded[2], decoded[3]]) as usize;
    if declared_size < 128 || declared_size > decoded.len() {
        return Err(say!(
            "ICC header profile size ({}) is invalid for {}-byte stream",
            declared_size,
            decoded.len()
        ));
    }
    if &decoded[36..40] != b"acsp" {
        return Err(say!(
            "ICC profile header is missing required 'acsp' signature at offset 36"
        ));
    }
    let space = match &decoded[16..20] {
        b"RGB " => IccColorSpace::Rgb,
        b"CMYK" => IccColorSpace::Cmyk,
        b"GRAY" => IccColorSpace::Gray,
        other => {
            let tag = String::from_utf8_lossy(other);
            return Err(say!(
                "ICC profile color space '{}' is not supported for PDF/A-2u OutputIntent (expected RGB, CMYK, or GRAY)",
                tag
            ));
        }
    };
    if let Object::Int(n) = doc.entry(stream_dict, "N")
        && n != space.expected_components()
    {
        return Err(say!(
            "ICC profile stream /N {} does not match ICC {} color space ({} components)",
            n,
            space.label(),
            space.expected_components()
        ));
    }
    Ok(space)
}

#[derive(Default)]
pub(super) struct DeviceColorUsage {
    pub(super) rgb: bool,
    pub(super) cmyk: bool,
    pub(super) incomplete: Option<String>,
}

pub(super) fn scan_object_device_color(
    doc: &mut Document<'_>,
    obj: &Object,
    depth: usize,
    usage: &mut DeviceColorUsage,
) {
    if depth > 16 || usage.incomplete.is_some() {
        return;
    }
    if !doc.visit(1) {
        return;
    }
    let resolved = match doc.resolve(obj) {
        Ok(val) => val,
        Err(err) => {
            usage.incomplete = Some(say!("could not resolve ColorSpace object: {}", err));
            return;
        }
    };
    match resolved {
        Object::Name(name) => match name.as_ref() {
            "DeviceRGB" => usage.rgb = true,
            "DeviceCMYK" => usage.cmyk = true,
            _ => {}
        },
        Object::Array(items) => {
            for item in items.iter() {
                scan_object_device_color(doc, item, depth + 1, usage);
            }
        }
        Object::Dict(dict) => {
            for val in dict.values() {
                scan_object_device_color(doc, val, depth + 1, usage);
            }
        }
        _ => {}
    }
}

pub(super) fn scan_content_device_color(
    doc: &mut Document<'_>,
    stream: &[u8],
    usage: &mut DeviceColorUsage,
) {
    let mut cursor = Counted::new(stream, 0, doc.max_depth(), MAX_CONTENT_TOKENS);
    let mut in_inline_dict = false;
    let mut after_cs = false;
    loop {
        match cursor.next_token() {
            Ok(Some(Token::Name(name))) => {
                if name.as_bytes() == b"DeviceRGB" {
                    usage.rgb = true;
                } else if name.as_bytes() == b"DeviceCMYK" {
                    usage.cmyk = true;
                } else if in_inline_dict && after_cs {
                    if name.as_bytes() == b"RGB" {
                        usage.rgb = true;
                    } else if name.as_bytes() == b"CMYK" {
                        usage.cmyk = true;
                    }
                }
                after_cs = name.as_bytes() == b"CS";
            }
            Ok(Some(Token::Keyword(word))) => {
                if !in_inline_dict {
                    match word {
                        b"rg" | b"RG" => usage.rgb = true,
                        b"k" | b"K" => usage.cmyk = true,
                        b"BI" => in_inline_dict = true,
                        _ => {}
                    }
                } else if word == b"ID" {
                    in_inline_dict = false;
                    cursor.skip_inline_image_data();
                }
                after_cs = false;
            }
            Ok(Some(_)) => after_cs = false,
            Ok(None) => break,
            Err(_) => {
                doc.limited |= cursor.at_token_limit();
                usage.incomplete =
                    Some(say!("content stream color-space scan exceeded lexer limit"));
                break;
            }
        }
    }
}

#[inline(never)]
pub(super) fn scan_device_color_spaces(doc: &mut Document<'_>, pages: &[Page]) -> DeviceColorUsage {
    let mut usage = DeviceColorUsage::default();
    let mut visited_xobjs: HashSet<u32> = HashSet::new();
    let mut res_nodes = 0usize;
    let mut resource_queue: Vec<(Rc<Dict>, usize)> = Vec::new();

    for (idx, page) in pages.iter().enumerate() {
        match page_content_bytes(doc, page) {
            Ok(stream) => scan_content_device_color(doc, &stream, &mut usage),
            Err(reason) => {
                usage.incomplete = Some(say!("page {}: {}", idx + 1, reason));
                return usage;
            }
        }
        if usage.incomplete.is_some() {
            return usage;
        }
        resource_queue.push((Rc::clone(&page.resources), 0));
    }

    while let Some((res_dict, depth)) = resource_queue.pop() {
        res_nodes += 1;
        if res_nodes > MAX_RESOURCE_NODES {
            usage.incomplete = Some(say!(
                "resource traversal exceeded {}-node limit during color-space audit",
                MAX_RESOURCE_NODES
            ));
            return usage;
        }
        if depth > MAX_XOBJECT_DEPTH {
            doc.limited = true;
            usage.incomplete = Some(say!(
                "Form XObject nesting exceeded {}-level limit during color-space audit",
                MAX_XOBJECT_DEPTH
            ));
            return usage;
        }
        let spaces = doc.entry(&res_dict, "ColorSpace");
        scan_object_device_color(doc, &spaces, 0, &mut usage);
        if usage.incomplete.is_some() {
            return usage;
        }
        if let Some(xobj_dict) = doc.entry_dict(&res_dict, "XObject") {
            for xval in xobj_dict.values() {
                if !doc.visit(1) {
                    return usage;
                }
                if let Some(id) = xval.ref_id()
                    && !visited_xobjs.insert(id)
                {
                    continue;
                }
                let Object::Stream(stream) = doc.value(xval) else {
                    continue;
                };
                let subtype = doc.entry(&stream.dict, "Subtype");
                match subtype.as_name() {
                    Some("Image") => {
                        let space = doc.entry(&stream.dict, "ColorSpace");
                        scan_object_device_color(doc, &space, 0, &mut usage);
                    }
                    Some("Form") => {
                        match doc.data(&stream, "Form XObject ") {
                            Ok(bytes) => scan_content_device_color(doc, &bytes, &mut usage),
                            Err(reason) => usage.incomplete = Some(reason),
                        }
                        if usage.incomplete.is_none()
                            && let Some(resources) = doc.entry_dict(&stream.dict, "Resources")
                        {
                            resource_queue.push((resources, depth + 1));
                        }
                    }
                    _ => {}
                }
                if usage.incomplete.is_some() {
                    return usage;
                }
            }
        }
    }

    usage
}

#[inline(never)]
pub(super) fn check_output_intents(
    doc: &mut Document<'_>,
    catalog: &Dict,
    pages: &[Page],
) -> Verdict {
    let Ok(intents) = doc.lookup(catalog, "OutputIntents") else {
        return (false, say!("Catalog /OutputIntents could not be resolved."));
    };
    let Some(items) = intents.as_array() else {
        return (
            false,
            say!("Catalog is missing /OutputIntents array required for PDF/A-2u."),
        );
    };
    let mut profile_space: Option<IccColorSpace> = None;
    let mut profile_errors: Vec<String> = Vec::new();
    for item in items {
        let resolved = doc.value(item);
        let Some(dict) = resolved.as_dict() else {
            continue;
        };
        if !doc.has_name(dict, "S", "GTS_PDFA1") {
            continue;
        }
        let reason = match doc.entry(dict, "DestOutputProfile") {
            Object::Stream(icc) => match doc.decode_stream(&icc) {
                Ok(Ok(decoded)) => match validate_icc_profile(&decoded, &icc.dict, doc) {
                    Ok(space) => {
                        profile_space = Some(space);
                        break;
                    }
                    Err(reason) => reason,
                },
                Ok(Err(msg)) => say!("ICC stream decode failed: {}", msg),
                Err(err) => say!("ICC stream error: {}", err),
            },
            _ => say!("missing /DestOutputProfile stream"),
        };
        list(&mut profile_errors, reason);
    }
    let Some(space) = profile_space else {
        let detail = if profile_errors.is_empty() {
            say!(
                "Catalog /OutputIntents has no /GTS_PDFA1 entry with a valid /DestOutputProfile ICC profile."
            )
        } else {
            say!(
                "Invalid /GTS_PDFA1 OutputIntent ICC profile: {}.",
                profile_errors.join("; ")
            )
        };
        return (false, detail);
    };

    let usage = scan_device_color_spaces(doc, pages);
    if let Some(reason) = usage.incomplete {
        return (
            false,
            say!(
                "Could not verify color space compatibility with OutputIntent: {}.",
                reason
            ),
        );
    }
    if usage.rgb && space != IccColorSpace::Rgb {
        return (
            false,
            say!(
                "PDF uses DeviceRGB color space but /GTS_PDFA1 OutputIntent ICC profile is {} (expected RGB).",
                space.label()
            ),
        );
    }
    if usage.cmyk && space != IccColorSpace::Cmyk {
        return (
            false,
            say!(
                "PDF uses DeviceCMYK color space but /GTS_PDFA1 OutputIntent ICC profile is {} (expected CMYK).",
                space.label()
            ),
        );
    }
    (
        true,
        say!(
            "Catalog has /OutputIntents with /S /GTS_PDFA1 and valid {} ICC /DestOutputProfile matching device color space usage.",
            space.label()
        ),
    )
}
