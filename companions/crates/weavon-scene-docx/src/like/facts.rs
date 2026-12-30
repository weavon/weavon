//! Facts about a text that a style can state: its direction and its languages.
//!
//! A new look must not change them, so they move from the styles to the text.

use crate::model::{
    Block, ParaProps, RunProps, StyleKind, StyleSheet, for_each_block_mut, for_each_inline_mut,
};

/// States the direction and the languages of each text in its direct format.
/// `common` has the languages that need no statement.
pub(super) fn state(sheet: &StyleSheet, blocks: &mut [Block], common: &RunProps) {
    for_each_block_mut(blocks, &mut |block| {
        let Block::Paragraph(paragraph) = block else {
            return;
        };
        let style = sheet.paragraph_style(paragraph.style.as_ref(), paragraph.role);
        let (para, run) = sheet.resolve(style);
        let right_to_left = paragraph.props.right_to_left.or(para.right_to_left);
        paragraph.props.right_to_left = right_to_left.filter(|value| *value);
        for_each_inline_mut(&mut paragraph.content, &mut |inline| {
            for text in inline.runs_mut() {
                let look = sheet.text_look(&run, text.style.as_ref());
                let props = &mut text.props;
                let right_to_left = props.right_to_left.or(look.right_to_left);
                props.right_to_left = right_to_left.filter(|value| *value);
                for (own, style, common) in [
                    (&mut props.language, look.language, &common.language),
                    (
                        &mut props.language_east_asia,
                        look.language_east_asia,
                        &common.language_east_asia,
                    ),
                    (
                        &mut props.language_complex,
                        look.language_complex,
                        &common.language_complex,
                    ),
                ] {
                    *own = own
                        .take()
                        .or(style)
                        .filter(|value| Some(value) != common.as_ref());
                }
            }
        });
    });
}

/// Removes the direction and the languages from the styles.
pub(super) fn remove(sheet: &mut StyleSheet) {
    clear(&mut sheet.defaults.para, &mut sheet.defaults.run);
    for style in &mut sheet.styles {
        clear(&mut style.para, &mut style.run);
        if let StyleKind::Table(table) = &mut style.kind {
            for part in table.parts.values_mut() {
                clear(&mut part.para, &mut part.run);
            }
        }
    }
}

pub(super) fn clear(para: &mut ParaProps, run: &mut RunProps) {
    para.right_to_left = None;
    run.right_to_left = None;
    run.language = None;
    run.language_east_asia = None;
    run.language_complex = None;
}

/// Copies the languages of `from`.
pub(super) fn copy_languages(from: &RunProps, to: &mut RunProps) {
    to.language.clone_from(&from.language);
    to.language_east_asia.clone_from(&from.language_east_asia);
    to.language_complex.clone_from(&from.language_complex);
}
