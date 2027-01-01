use super::*;
use weavon_ast::join_text;

/// Writes an image object and its soft mask.
pub(super) fn write_image(
    file: &mut PdfFile,
    image: &Image,
    id: u32,
    alpha_id: Option<u32>,
) -> Result<()> {
    let size = say!(
        " /Type /XObject /Subtype /Image /Width {} /Height {}",
        image.width,
        image.height
    );
    let mut entries = say!(
        "{} /ColorSpace /{} /BitsPerComponent 8",
        size,
        image.color.name()
    );
    entries.push_str(match image.filter {
        Filter::Dct => " /Filter /DCTDecode",
        Filter::Flate => " /Filter /FlateDecode",
    });
    if image.inverted {
        entries.push_str(cold!(" /Decode [1 0 1 0 1 0 1 0]"));
    }
    if let Some(alpha_id) = alpha_id {
        entries.push_str(" /SMask");
        push_ref(&mut entries, alpha_id);
    }
    file.stream(id, &entries, &image.data)?;
    if let (Some(alpha_id), Some(alpha)) = (alpha_id, &image.alpha) {
        file.stream(
            alpha_id,
            &say!(
                "{} /ColorSpace /DeviceGray /BitsPerComponent 8 /Filter /FlateDecode",
                size
            ),
            alpha,
        )?;
    }
    Ok(())
}

/// Writes a form XObject. Its matrix maps the form to the unit square, as
/// an image, so one drawing operator places both.
pub(super) fn write_form(
    file: &mut PdfFile,
    form: &Form,
    id: u32,
    resources: u32,
    font_entries: &str,
    maps: &GlyphMaps,
) -> Result<()> {
    match form {
        Form::Vector {
            ops,
            width,
            height,
            resources: vector,
        } => {
            let (w, h) = (width.max(0.01), height.max(0.01));
            let res_id = if *vector == PdfResources::default() {
                resources
            } else {
                write_vector_resources(file, vector, font_entries, maps)?
            };
            file.flate_stream(
                id,
                &say!(
                    " /Type /XObject /Subtype /Form /BBox [0 0 {} {}] /Matrix [{} 0 0 {} 0 0] /Resources {} 0 R",
                    Num(w),
                    Num(h),
                    Real(1.0 / w),
                    Real(1.0 / h),
                    res_id
                ),
                &remap_glyphs(ops, maps),
            )
        }
        Form::Page(page) => write_page_form(file, page, id),
        Form::Svg { .. } => file.flate_stream(
            id,
            &say!(
                " /Type /XObject /Subtype /Form /BBox [0 0 1 1] /Resources {} 0 R",
                resources
            ),
            b"",
        ),
    }
}

/// Writes the resources object of a vector form, and the pattern, form and
/// image streams that it names. The patterns and the forms use the same
/// resources object. Returns its number.
fn write_vector_resources(
    file: &mut PdfFile,
    vector: &PdfResources,
    font_entries: &str,
    maps: &GlyphMaps,
) -> Result<u32> {
    let id = file.alloc();
    let xobject_ids = file.alloc_many(vector.xobjects.len());
    let mut dict = join_text!("<< /Font <<", font_entries, " >> /ExtGState <<");
    for gs in &vector.gstates {
        dict.push_str(&say!(
            " /{} << /Type /ExtGState /ca {} /CA {} >>",
            gs.name,
            Real(f64::from(gs.fill_alpha)),
            Real(f64::from(gs.stroke_alpha))
        ));
    }
    for mask in &vector.soft_masks {
        if let Some(group) = xobject_ids.get(mask.group) {
            dict.push_str(&say!(
                " /{} << /Type /ExtGState /SMask << /Type /Mask /S /{} /G {} 0 R >> >>",
                mask.name,
                mask.subtype,
                group
            ));
        }
    }
    dict.push_str(" >> /Shading <<");
    push_direct(&mut dict, &vector.shadings);
    dict.push_str(" >> /Pattern <<");
    push_direct(&mut dict, &vector.shading_patterns);
    for pattern in &vector.patterns {
        let pattern_id = file.alloc();
        push_parts(&mut dict, &[" /", &pattern.name]);
        push_ref(&mut dict, pattern_id);
        file.flate_stream(
            pattern_id,
            &join_text!(pattern.entries, " /Resources ", id, " 0 R"),
            &remap_glyphs(&pattern.content, maps),
        )?;
    }
    dict.push_str(" >> /XObject <<");
    for (xobject, &xobject_id) in vector.xobjects.iter().zip(&xobject_ids) {
        push_parts(&mut dict, &[" /", &xobject.name]);
        push_ref(&mut dict, xobject_id);
        let mut entries = xobject.entries.clone();
        match &xobject.data {
            PdfXObjectData::Form(content) => {
                entries.push_str(" /Resources");
                push_ref(&mut entries, id);
                let content = remap_glyphs(content, maps);
                file.flate_stream(xobject_id, &entries, &content)?;
            }
            PdfXObjectData::Image(samples) => {
                entries.push_str(" /Filter /FlateDecode");
                if let Some(&alpha) = xobject.soft_mask.and_then(|index| xobject_ids.get(index)) {
                    entries.push_str(" /SMask");
                    push_ref(&mut entries, alpha);
                }
                file.stream(xobject_id, &entries, samples)?;
            }
        }
    }
    dict.push_str(cold!(" >> /ProcSet [/PDF /Text /ImageB /ImageC] >>"));
    file.object(id, &dict)?;
    Ok(id)
}

fn push_direct(dict: &mut String, resources: &[PdfDirectResource]) {
    for resource in resources {
        let _ = write!(dict, " /{} {}", resource.name, resource.dict);
    }
}

/// Writes the copied objects of each imported PDF once and emits each of its pages
/// as a standalone `/Page` object, preserving `/Annots`, `/Group`, and `/UserUnit`.
/// When stamped with watermark/Bates overlays, wraps the imported page's content
/// stream inside an isolated Form XObject so unbalanced `q`/`Q` or graphics state
/// mutations in the imported page can never corrupt the stamps.
#[expect(
    clippy::too_many_arguments,
    reason = "imported page emission coordinates document objects, stamps, and global page indexing"
)]
pub(super) fn write_imported_documents(
    file: &mut PdfFile,
    docs: &[ImportedDocument],
    docs_page_ids: &[Vec<(u32, u32)>],
    pages_parent: u32,
    font_entries: &str,
    watermark_gs_id: Option<u32>,
    maps: &GlyphMaps,
    overlays: &[DisplayList],
    global_page_idx: &mut usize,
    context: &Context,
) -> Result<()> {
    for (doc, doc_page_ids) in docs.iter().zip(docs_page_ids) {
        let imported_page_obj_ids: Vec<u32> = doc_page_ids.iter().map(|(id, _)| *id).collect();
        let obj_ids = file.alloc_many(doc.objects.len());
        for (object, &object_id) in doc.objects.iter().zip(&obj_ids) {
            context.check_deadline()?;
            let length = object.stream.as_ref().map(Vec::len);
            let body = match length {
                Some(_) => {
                    doc.serialize_dict(&object.value, &obj_ids, &imported_page_obj_ids, length)
                }
                None => doc.serialize(&object.value, &obj_ids, &imported_page_obj_ids),
            };
            write_copied_object(file, object_id, &body, object.stream.as_deref())?;
        }

        for (page, &(page_id, content_id)) in doc.pages.iter().zip(doc_page_ids) {
            context.check_deadline()?;
            let overlay = overlays.get(*global_page_idx).filter(|ops| !ops.is_empty());
            *global_page_idx += 1;

            let imported_resources =
                doc.serialize(&page.resources, &obj_ids, &imported_page_obj_ids);
            let [mx1, my1, mx2, my2] = page.media_box;
            let resources_str = if let Some(overlay) = overlay {
                // Wrap imported page content in a Form XObject so its graphics state and
                // resource namespace are completely isolated from our watermark/Bates stamps.
                let form_id = file.alloc();
                let [bx1, by1, bx2, by2] = match page.crop_box {
                    Some([cx1, cy1, cx2, cy2]) => {
                        [mx1.min(cx1), my1.min(cy1), mx2.max(cx2), my2.max(cy2)]
                    }
                    None => [mx1, my1, mx2, my2],
                };
                file.flate_stream(
                    form_id,
                    &say!(
                        " /Type /XObject /Subtype /Form /BBox {} /Resources {}",
                        rect_text([bx1, by1, bx2, by2]),
                        imported_resources
                    ),
                    &page.content,
                )?;

                let remapped = subset_content(overlay, maps);
                let content = [&b"q\n/WvnImpPage Do\nQ\n"[..], &remapped].concat();
                file.flate_stream(content_id, "", &content)?;

                let gs_entry = watermark_gs_id.map_or(String::new(), |gs_id| {
                    join_text!(" /ExtGState << /", WATERMARK_GS_NAME, " ", gs_id, " 0 R >>")
                });
                say!(
                    "<< /XObject << /WvnImpPage {} 0 R >> /Font <<{} >>{} /ProcSet [/PDF /Text /ImageB /ImageC /ImageI] >>",
                    form_id,
                    font_entries,
                    gs_entry
                )
            } else {
                file.flate_stream(content_id, "", &page.content)?;
                imported_resources
            };

            let media_box = rect_text(page.media_box);
            let crop_box = page.crop_box.map_or(String::new(), |crop_box| {
                join_text!(" /CropBox ", rect_text(crop_box))
            });
            let rotate = page
                .rotate
                .filter(|&angle| angle != 0)
                .map_or(String::new(), |angle| join_text!(" /Rotate ", angle));
            let annots = page.annots.as_ref().map_or(String::new(), |obj| {
                join_text!(
                    " /Annots ",
                    doc.serialize(obj, &obj_ids, &imported_page_obj_ids),
                    " /Tabs /S"
                )
            });
            let group = page.group.as_ref().map_or(String::new(), |obj| {
                join_text!(
                    " /Group ",
                    doc.serialize(obj, &obj_ids, &imported_page_obj_ids)
                )
            });
            let user_unit = page
                .user_unit
                .map_or(String::new(), |u| join_text!(" /UserUnit ", Real(u)));
            file.object(
                page_id,
                &say!(
                    "<< /Type /Page /Parent {} 0 R /MediaBox {}{}{}{}{}{} /Resources {} /Contents {} 0 R >>",
                    pages_parent,
                    media_box,
                    crop_box,
                    rotate,
                    user_unit,
                    group,
                    annots,
                    resources_str,
                    content_id
                ),
            )?;
        }
    }
    Ok(())
}

/// Writes an imported page as a form XObject with its objects.
pub(super) fn write_page_form(file: &mut PdfFile, page: &ImportedPage, id: u32) -> Result<()> {
    let ids = file.alloc_many(page.objects.len());
    for (object, &object_id) in page.objects.iter().zip(&ids) {
        let length = object.stream.as_ref().map(Vec::len);
        let body = match length {
            Some(_) => page.serialize_dict(&object.value, &ids, length),
            None => page.serialize(&object.value, &ids),
        };
        write_copied_object(file, object_id, &body, object.stream.as_deref())?;
    }
    let [x1, y1, x2, y2] = page.bbox;
    let (w, h) = ((x2 - x1).max(0.01), (y2 - y1).max(0.01));
    file.flate_stream(
        id,
        &say!(
            " /Type /XObject /Subtype /Form /BBox {} /Matrix [{} 0 0 {} {} {}] /Resources {}",
            rect_text(page.bbox),
            Real(1.0 / w),
            Real(1.0 / h),
            Real(-x1 / w),
            Real(-y1 / h),
            page.serialize(&page.resources, &ids)
        ),
        &page.content,
    )
}

/// Writes an object of an imported PDF. `body` is its dictionary when it has
/// stream `data`, else its value.
fn write_copied_object(file: &mut PdfFile, id: u32, body: &str, data: Option<&[u8]>) -> Result<()> {
    file.begin(id);
    file.buf.extend_from_slice(body.as_bytes());
    if let Some(data) = data {
        file.buf.extend_from_slice(b"\nstream\n");
        file.buf.extend_from_slice(data);
        file.buf.extend_from_slice(b"\nendstream");
    }
    file.end()
}

pub(super) fn rect_text(rect: [f64; 4]) -> String {
    let mut out = String::new();
    push_rect(&mut out, rect);
    out
}
