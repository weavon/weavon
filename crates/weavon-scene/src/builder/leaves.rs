//! The tokens of each leaf and the run token that each one matches.

use weavon_ast::align::{Budget, Edit, SearchLimits, myers};

use super::*;
use crate::doc::LeafSource;
use crate::tokens::{RunToken, RunTokenizer, Token, image_key, node_tokens};

const SOURCE_MAP: SearchLimits = SearchLimits {
    max_edit_distance: 64,
    max_work: usize::MAX,
};

impl SceneBuilder {
    pub(super) fn leaf_sources(&mut self, nodes: &[tree::TreeNode<'_>]) -> Result<(), SceneError> {
        for (i, node) in nodes.iter().enumerate() {
            let Some(Attach::Paras { pieces }) = &self.doc.mirror[i].attach else {
                continue;
            };
            let Some(tokens) = node_tokens(node) else {
                continue;
            };
            let doc = &self.doc;
            let image = |drawing: DrawingId| match &doc.drawings[drawing.index()].content {
                DrawingContent::Picture { src } => Some(image_key(src)),
                _ => None,
            };
            let mut runs = RunTokenizer::new(&image);
            for (k, piece) in pieces.get().iter().enumerate() {
                if k > 0 {
                    let prev = pieces.get().at(k - 1);
                    runs.para_end(prev.para, crate::tokens::RunPos::new(prev.runs.end, 0));
                }
                runs.runs(
                    piece.para,
                    &doc.paras[piece.para.index()].runs,
                    piece.runs.clone(),
                );
            }
            let runs = runs.out;
            let map = source_map(tokens.tokens(), &runs);
            let bytes = tokens.bytes()
                + runs.len() * size_of::<RunToken>()
                + map.len() * size_of::<Option<u32>>();
            self.charge(bytes)?;
            self.doc
                .leaves
                .insert(NodeIx(i as u32), LeafSource { tokens, runs, map });
        }
        Ok(())
    }
}

fn source_map(tokens: &[Token], runs: &[RunToken]) -> Vec<Option<u32>> {
    let (n, m) = (tokens.len(), runs.len());
    let mut map = vec![None; n];
    let shorter = n.min(m);
    let prefix = (0..shorter)
        .take_while(|&i| runs[i].matches(&tokens[i]))
        .count();
    let suffix = (0..shorter - prefix)
        .take_while(|&i| runs.at(m - 1 - i).matches(tokens.at(n - 1 - i)))
        .count();
    for (i, slot) in map.iter_mut().enumerate().take(prefix) {
        *slot = Some(i as u32);
    }
    for i in 0..suffix {
        *map.at_mut(n - 1 - i) = Some((m - 1 - i) as u32);
    }
    let (mid_n, mid_m) = (n - prefix - suffix, m - prefix - suffix);
    if mid_n == 0 || mid_m == 0 {
        return map;
    }
    let mut yes = || true;
    let mut budget = Budget::new(usize::MAX, &mut yes);
    let eq = |i: usize, j: usize| runs.at(prefix + j).matches(tokens.at(prefix + i));
    if let Some(edits) = myers(mid_n, mid_m, SOURCE_MAP, &mut budget, eq) {
        let (mut i, mut j) = (prefix, prefix);
        for edit in edits {
            match edit {
                Edit::Same => {
                    *map.at_mut(i) = Some(j as u32);
                    i += 1;
                    j += 1;
                }
                Edit::Old => i += 1,
                Edit::New => j += 1,
            }
        }
    }
    map
}
