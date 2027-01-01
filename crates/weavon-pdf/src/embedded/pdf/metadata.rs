use super::*;

/// Returns a language tag with only letters, digits and hyphens, or `en`
/// for an empty tag.
pub(super) fn language_tag(lang: &str) -> String {
    let tag: String = lang
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .take(35)
        .collect();
    let tag = tag.trim_matches('-');
    if tag.is_empty() {
        "en".to_owned()
    } else {
        tag.to_owned()
    }
}

/// Escapes text for XML. Characters that XML 1.0 does not allow are
/// left out: control characters other than tab and line feed, and the
/// noncharacters U+FFFE and U+FFFF.
pub(super) fn xml_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c if c.is_control() && !matches!(c, '\t' | '\n') => {}
            '\u{FFFE}' | '\u{FFFF}' => {}
            c => out.push(c),
        }
    }
    out
}

/// Returns the XMP metadata packet. The date is the date of the
/// information dictionary, so both agree.
pub(super) fn xmp(info: &DocInfo, lang: &str, seconds: i64, profile: Profile) -> String {
    let (year, month, day, in_day) = date_parts(seconds);
    let mut date = String::with_capacity(20);
    push_digits(&mut date, year, 4);
    for (sep, value) in [
        ('-', i64::from(month)),
        ('-', i64::from(day)),
        ('T', in_day / 3600),
        (':', in_day % 3600 / 60),
        (':', in_day % 60),
    ] {
        date.push(sep);
        push_digits(&mut date, value, 2);
    }
    date.push('Z');
    let mut out = crate::cold_tables::text(crate::cold_tables::XMP_HEADER).to_owned();
    if let Some(title) = &info.title {
        out.push_str(&say!(
            "<dc:title><rdf:Alt><rdf:li xml:lang=\"x-default\">{}</rdf:li></rdf:Alt></dc:title>",
            xml_escape(title)
        ));
        out.push('\n');
    }
    if !info.authors.is_empty() {
        out.push_str(&say!(
            "<dc:creator><rdf:Seq><rdf:li>{}</rdf:li></rdf:Seq></dc:creator>",
            xml_escape(&info.authors.join(", "))
        ));
        out.push('\n');
    }
    out.push_str(&say!(
        "<dc:language><rdf:Bag><rdf:li>{}</rdf:li></rdf:Bag></dc:language>
<xmp:CreateDate>{}</xmp:CreateDate>
<xmp:ModifyDate>{}</xmp:ModifyDate>
<xmp:MetadataDate>{}</xmp:MetadataDate>
<xmp:CreatorTool>Weavon</xmp:CreatorTool>
<pdf:Producer>Weavon Embedded PDF Engine</pdf:Producer>
",
        lang,
        date,
        date,
        date
    ));
    if let Some(level) = profile.archive {
        out.push_str(&say!(
            "<pdfaid:part>2</pdfaid:part>
<pdfaid:conformance>{}</pdfaid:conformance>
",
            level
        ));
    }
    if profile.ua {
        out.push_str(cold!("<pdfuaid:part>1</pdfuaid:part>"));
        out.push('\n');
    }
    out.push_str("</rdf:Description>\n");
    if profile.archive.is_some() && profile.ua {
        out.push_str(crate::cold_tables::text(
            crate::cold_tables::PDFUA_EXTENSION,
        ));
    }
    out.push_str(cold!(
        "</rdf:RDF>
</x:xmpmeta>
<?xpacket end=\"r\"?>"
    ));
    out
}

/// A number with up to six decimals, for matrix entries.
pub(super) struct Real(pub(super) f64);

#[inline(never)]
pub(super) fn push_real(out: &mut String, value: f64) {
    let value = if value.is_finite() {
        value.clamp(-1e9, 1e9)
    } else {
        0.0
    };
    let scaled = (value * 1_000_000.0).round() as i64;
    if scaled == 0 {
        out.push('0');
        return;
    }
    if scaled < 0 {
        out.push('-');
    }
    let abs = scaled.unsigned_abs();
    push_u64(out, abs / 1_000_000);
    let mut frac = abs % 1_000_000;
    if frac != 0 {
        out.push('.');
        while frac != 0 {
            out.push(char::from(b'0' + (frac / 100_000) as u8));
            frac = (frac % 100_000) * 10;
        }
    }
}

impl fmt::Display for Real {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut text = String::new();
        push_real(&mut text, self.0);
        f.write_str(&text)
    }
}

/// Writes the outline tree. Each heading is the child of the nearest
/// earlier heading with a lower level.
pub(super) fn write_outlines(
    file: &mut PdfFile,
    root: u32,
    ids: &[u32],
    outlines: &[Outline],
    dest: &dyn Fn(usize, f64, f64) -> String,
    context: &Context,
) -> Result<()> {
    let count = outlines.len();
    let mut parent: Vec<Option<usize>> = vec![None; count];
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); count];
    let mut top: Vec<usize> = Vec::new();
    let mut stack: Vec<usize> = Vec::new();
    let id_of = |idx: usize| ids.get(idx).copied().unwrap_or(0);
    for (index, outline) in outlines.iter().enumerate() {
        while stack
            .last()
            .is_some_and(|&open| outlines.get(open).is_some_and(|o| o.level >= outline.level))
        {
            stack.pop();
        }
        match stack.last() {
            Some(&open) => {
                if let Some(slot) = parent.get_mut(index) {
                    *slot = Some(open);
                }
                if let Some(list) = children.get_mut(open) {
                    list.push(index);
                }
            }
            None => top.push(index),
        }
        stack.push(index);
    }
    // Each item comes after its descendants in walk order, so one reverse
    // pass gives the descendant counts.
    let mut descendants = vec![0usize; count];
    for index in (0..count).rev() {
        if let Some(open) = parent.get(index).copied().flatten() {
            let add = descendants.get(index).copied().unwrap_or(0) + 1;
            if let Some(slot) = descendants.get_mut(open) {
                *slot += add;
            }
        }
    }
    let mut prev: Vec<Option<usize>> = vec![None; count];
    let mut next: Vec<Option<usize>> = vec![None; count];
    for list in children.iter().chain(std::iter::once(&top)) {
        for pair in list.windows(2) {
            if let [a, b] = *pair {
                if let Some(slot) = next.get_mut(a) {
                    *slot = Some(b);
                }
                if let Some(slot) = prev.get_mut(b) {
                    *slot = Some(a);
                }
            }
        }
    }
    for (index, outline) in outlines.iter().enumerate() {
        if index.is_multiple_of(4096) {
            context.check_deadline()?;
        }
        let mut body = weavon_ast::join_text!(
            "<< /Title ",
            text_string(&outline.title),
            " /Parent ",
            parent.get(index).copied().flatten().map_or(root, id_of),
            " 0 R"
        );
        if let Some(before) = prev.get(index).copied().flatten() {
            body.push_str(" /Prev");
            push_ref(&mut body, id_of(before));
        }
        if let Some(after) = next.get(index).copied().flatten() {
            body.push_str(" /Next");
            push_ref(&mut body, id_of(after));
        }
        if let Some(ch) = children.get(index)
            && let (Some(&first), Some(&last)) = (ch.first(), ch.last())
        {
            body.push_str(&say!(
                " /First {} 0 R /Last {} 0 R /Count {}",
                id_of(first),
                id_of(last),
                descendants.get(index).copied().unwrap_or(0)
            ));
        }
        push_parts(
            &mut body,
            &[" /Dest ", &dest(outline.page, outline.x, outline.y), " >>"],
        );
        file.object(id_of(index), &body)?;
    }
    let first = top.first().map_or(0, |&index| id_of(index));
    let last = top.last().map_or(0, |&index| id_of(index));
    file.object(
        root,
        &say!(
            "<< /Type /Outlines /First {} 0 R /Last {} 0 R /Count {} >>",
            first,
            last,
            count
        ),
    )
}
