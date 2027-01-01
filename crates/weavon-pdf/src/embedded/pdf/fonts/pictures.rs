//! `Type3` fonts for the glyphs that a font draws in color layers or as
//! images. PDF has no other way to select a picture as text.

use weavon_archive::media::base64_encode;
use weavon_font::{Affine, Color, to_unicode_cmap_of_bytes};
use weavon_typeset::font::{PICTURES_PER_FONT, Picture, picture};
use weavon_typeset::graphics::Graphics as _;

use super::super::super::image::{ImageLimit, ImageStore};
use super::layers::{Painter, tree};
use super::*;

pub(super) fn write_picture_font(
    file: &mut PdfFile,
    face: &Face,
    first: usize,
    context: &mut Context,
) -> Result<u32> {
    let data = face.data.face();
    let mut painter = Painter::new(file, face.data.face());
    let mut images = ImageStore::new(
        true,
        ImageLimit::new(None, context.limits.max_output_size),
        String::new(),
    );
    let mut image_ids: Vec<(u32, Option<u32>)> = Vec::new();
    let (mut names, mut procs, mut widths) = (String::new(), String::new(), String::new());
    for (code, (glyph, _)) in face.pictures.from(first).enumerate() {
        context.check_deadline()?;
        let width = data.advance(*glyph);
        let mut content = weavon_ast::join_text!(width, " 0 d0\n");
        match picture(&face.data, *glyph, Color::BLACK) {
            Some(Picture::Layers(ops)) => {
                let other = match picture(&face.data, *glyph, Color::WHITE) {
                    Some(Picture::Layers(ops)) => ops,
                    _ => Vec::new(),
                };
                painter.paint(&mut content, &tree(&ops, &other))?;
            }
            Some(Picture::Image(image)) => {
                let url =
                    weavon_ast::join_text!("data:image/png;base64,", base64_encode(image.png));
                if let Some(graphic) = images.image(context, &url, "")? {
                    while image_ids.len() <= graphic.index {
                        image_ids.put((painter.file.alloc(), None));
                    }
                    if let Some(&(id, _)) = image_ids.get(graphic.index) {
                        push_matrix(&mut content, &image.placement);
                        push_parts(&mut content, &["/", &painter.xobject(id), " Do"]);
                    }
                }
            }
            None => {}
        }
        let id = painter.file.alloc();
        painter.file.flate_stream(id, "", content.as_bytes())?;
        names.push_str(" /g");
        push_u64(&mut names, code as u64);
        procs.push_str(" /g");
        push_u64(&mut procs, code as u64);
        procs.push(' ');
        push_u64(&mut procs, u64::from(id));
        procs.push_str(" 0 R");
        widths.push(' ');
        push_u64(&mut widths, u64::from(width));
    }
    let mut count = face.pictures.from(first).count();
    if count < PICTURES_PER_FONT {
        let width = u32::from(data.units_per_em()) * 3 / 5;
        let id = painter.file.alloc();
        painter
            .file
            .flate_stream(id, "", weavon_ast::join_text!(width, " 0 d0").as_bytes())?;
        names.push_str(" /m");
        procs.push_str(" /m ");
        push_u64(&mut procs, u64::from(id));
        procs.push_str(" 0 R");
        widths.push(' ');
        push_u64(&mut widths, u64::from(width));
        count += 1;
    }
    let resources = painter.finish()?;
    for (image, (id, _)) in images.into_images().iter().zip(image_ids) {
        let alpha = image.alpha.is_some().then(|| file.alloc());
        write_image(file, image, id, alpha)?;
    }
    let texts = face.pictures.from(first);
    let cmap = to_unicode_cmap_of_bytes(texts.map(|(_, text)| text.iter().collect()));
    let (font, descriptor, to_unicode) = (file.alloc(), file.alloc(), file.alloc());
    file.flate_stream(to_unicode, "", &cmap)?;
    let name = base_name(&face.data);
    file.object(
        descriptor,
        &say!(
            "<< /Type /FontDescriptor /FontName /{} /Flags 4 /ItalicAngle 0 >>",
            name
        ),
    )?;
    let scale = 1.0 / f64::from(data.units_per_em().max(1));
    file.object(
        font,
        &say!(
            "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 0 0] /FontMatrix [{} 0 0 {} 0 0] /FirstChar 0 /LastChar {} /Widths [{} ] /Encoding << /Type /Encoding /Differences [0{}] >> /CharProcs <<{} >> /Resources {} 0 R /FontDescriptor {} 0 R /ToUnicode {} 0 R >>",
            scale,
            scale,
            count.saturating_sub(1),
            widths,
            names,
            procs,
            resources,
            descriptor,
            to_unicode
        ),
    )?;
    Ok(font)
}

pub(super) fn push_matrix(out: &mut String, matrix: &Affine) {
    for value in [
        matrix.xx, matrix.yx, matrix.xy, matrix.yy, matrix.dx, matrix.dy,
    ] {
        push_real(out, f64::from(value));
        out.push(' ');
    }
    out.push_str("cm ");
}
