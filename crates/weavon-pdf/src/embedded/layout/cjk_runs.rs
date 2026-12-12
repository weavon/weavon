//! CJK face selection for inline pieces.

use super::*;

impl Layout<'_, '_> {
    /// Gives each run of CJK text in `pieces` one CJK face (see
    /// [`Fonts::cjk_run_font`]). A letter of a different script, such as a
    /// Latin word, ends a run.
    pub(super) fn cjk_run_faces(&mut self, pieces: &mut [Piece]) -> Result<()> {
        if !self.ts.fonts.cjk_runs() {
            return Ok(());
        }
        let mut run: Vec<usize> = Vec::new();
        for index in 0..=pieces.len() {
            let (ends_run, has_cjk) = match pieces.get(index) {
                Some(Piece::Text(text, _)) => (
                    text.chars()
                        .any(|c| cjk::classify_char(c) == cjk::CjkClass::Alpha),
                    cjk::has_cjk(text),
                ),
                Some(_) => (false, false),
                None => (true, false),
            };
            if ends_run {
                self.cjk_run_face(pieces, &run)?;
                run.clear();
            }
            if has_cjk {
                run.push(index);
            }
        }
        Ok(())
    }

    /// Gives the text pieces `run` of each font family one CJK face.
    pub(super) fn cjk_run_face(&mut self, pieces: &mut [Piece], run: &[usize]) -> Result<()> {
        let mut families: Vec<(Font, String)> = Vec::new();
        for &index in run {
            let Some(Piece::Text(text, id)) = pieces.get(index) else {
                continue;
            };
            let font = self.ts.style(*id).font();
            match families.iter_mut().find(|(f, _)| *f == font) {
                Some((_, all)) => all.push_str(text),
                None => families.push((font, text.clone())),
            }
        }
        for (font, text) in families {
            let cjk = self.ts.fonts.cjk_run_font(font, &text).cjk();
            if cjk == 0 {
                continue;
            }
            for &index in run {
                let Some(Piece::Text(_, id)) = pieces.get_mut(index) else {
                    continue;
                };
                let mut style = self.ts.style(*id).clone();
                if style.font() != font {
                    continue;
                }
                style.cjk = cjk;
                *id = self.ts.intern(&style)?;
            }
        }
        Ok(())
    }
}
