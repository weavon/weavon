use super::*;
use weavon_ast::{is_name, join_text};
use weavon_typeset::tags::{Attributes, DOCUMENT, HeaderScope, Kid, StructTree};

/// A link annotation in the PDF file.
pub(super) struct AnnotRef {
    /// The object number.
    pub(super) obj: u32,
    pub(super) page: usize,
    /// The key of the annotation in the parent tree.
    pub(super) key: usize,
}

/// The PDF objects of a structure tree.
pub(super) struct TreeObjects {
    /// The object number of the structure tree root.
    pub(super) root: u32,
    pub(super) objects: Vec<(u32, String)>,
    pub(super) kept: Vec<bool>,
}

pub(super) fn tree_objects(
    tree: &StructTree,
    vertical: bool,
    alloc: &mut dyn FnMut() -> u32,
    page_ids: &[u32],
    annots: &[Option<AnnotRef>],
) -> TreeObjects {
    let count = tree.elems.len();
    let mut owners: Vec<Option<usize>> = vec![None; annots.len()];
    for (id, elem) in tree.elems.iter().enumerate() {
        for kid in &elem.kids {
            if let Kid::Annot(index) = kid
                && let Some(owner) = owners.get_mut(*index)
            {
                *owner = Some(id);
            }
        }
    }
    // Children come after their parents, so one reverse pass marks each
    // element that has content.
    let mut kept = vec![false; count];
    if let Some(doc) = kept.get_mut(DOCUMENT) {
        *doc = true;
    }
    for id in (1..count).rev() {
        let Some(elem) = tree.elems.get(id) else {
            continue;
        };
        let content = elem.kids.iter().any(|kid| match kid {
            Kid::Elem(child) => kept.get(*child).copied().unwrap_or(false),
            Kid::Mcid { .. } => true,
            Kid::Annot(index) => annots.get(*index).is_some_and(Option::is_some),
        });
        if content && let Some(slot) = kept.get_mut(id) {
            *slot = true;
        }
    }
    // A kept table keeps its empty cells, so each row has the same columns.
    for (id, elem) in tree.elems.iter().enumerate() {
        if is_name!(elem.tag, "TR" | "TH" | "TD")
            && kept.get(elem.parent).copied().unwrap_or(false)
            && let Some(slot) = kept.get_mut(id)
        {
            *slot = true;
        }
    }
    let root = alloc();
    let parent_tree = alloc();
    let mut ids = vec![0u32; count];
    for (&is_kept, slot) in kept.iter().zip(&mut ids) {
        if is_kept {
            *slot = alloc();
        }
    }
    let id_at = |slice: &[u32], i: usize| slice.get(i).copied().unwrap_or(0);

    let mut objects = Vec::new();
    let mut note_ids = Vec::new();
    for (id, ((elem, &is_kept), &elem_id)) in tree.elems.iter().zip(&kept).zip(&ids).enumerate() {
        if !is_kept {
            continue;
        }
        let first_page = elem.kids.iter().find_map(|kid| match kid {
            Kid::Mcid { page, .. } => Some(*page),
            _ => None,
        });
        let parent = if id == DOCUMENT {
            root
        } else {
            id_at(&ids, elem.parent)
        };
        let mut body = say!("<< /Type /StructElem /S /{} /P {} 0 R", elem.tag, parent);
        if elem.tag == "Note" {
            let note_id = join_text!("note-", note_ids.len() + 1);
            push_parts(&mut body, &[" /ID (", &note_id, ")"]);
            note_ids.put((note_id, elem_id));
        }
        if let Some(page) = first_page {
            body.push_str(" /Pg");
            push_ref(&mut body, id_at(page_ids, page));
        }
        let mut kids = Vec::new();
        for kid in &elem.kids {
            match *kid {
                Kid::Elem(child) if kept.get(child).copied().unwrap_or(false) => {
                    kids.push(join_text!(id_at(&ids, child), " 0 R"));
                }
                Kid::Elem(_) => {}
                Kid::Mcid { page, mcid } if Some(page) == first_page => {
                    kids.put(mcid.to_string());
                }
                Kid::Mcid { page, mcid } => kids.push(say!(
                    "<< /Type /MCR /Pg {} 0 R /MCID {} >>",
                    id_at(page_ids, page),
                    mcid
                )),
                Kid::Annot(index) => {
                    if let Some(Some(annot)) = annots.get(index) {
                        kids.push(join_text!(
                            "<< /Type /OBJR /Pg ",
                            id_at(page_ids, annot.page),
                            " 0 R /Obj ",
                            annot.obj,
                            " 0 R >>"
                        ));
                    }
                }
            }
        }
        push_parts(&mut body, &[" /K [", &kids.join(" "), "]"]);
        if let Some(alt) = &elem.alt {
            push_parts(&mut body, &[" /Alt ", &text_string(alt)]);
        }
        if vertical && id == DOCUMENT {
            body.push_str(cold!(" /A << /O /Layout /WritingMode /TbRl >>"));
        } else if let Some(attributes) = &elem.attributes {
            body.push_str(" /A << ");
            push_attributes(&mut body, attributes);
            body.push_str(" >>");
        }
        body.push_str(" >>");
        objects.push((elem_id, body));
    }

    let mut nums = String::new();
    for (page, mcids) in tree.parents.iter().enumerate() {
        let refs: Vec<String> = mcids
            .iter()
            .map(|id| join_text!(id_at(&ids, *id), " 0 R"))
            .collect();
        nums.push(' ');
        push_u64(&mut nums, page as u64);
        push_parts(&mut nums, &[" [", &refs.join(" "), "]"]);
    }
    let mut next_key = tree.parents.len();
    for (annot, owner) in annots.iter().zip(&owners) {
        if let (Some(annot), Some(owner)) = (annot, owner) {
            nums.push(' ');
            push_u64(&mut nums, annot.key as u64);
            push_ref(&mut nums, id_at(&ids, *owner));
            next_key = next_key.max(annot.key + 1);
        }
    }
    objects.push((parent_tree, join_text!("<< /Nums [", nums, " ] >>")));
    note_ids.sort_cold();
    let id_tree = if note_ids.is_empty() {
        String::new()
    } else {
        let names: Vec<String> = note_ids
            .iter()
            .map(|(note_id, elem_id)| join_text!("(", note_id, ") ", elem_id, " 0 R"))
            .collect();
        join_text!(" /IDTree << /Names [", names.join(" "), "] >>")
    };
    objects.push((
        root,
        say!(
            "<< /Type /StructTreeRoot /K {} 0 R /ParentTree {} 0 R /ParentTreeNextKey {}{} >>",
            id_at(&ids, DOCUMENT),
            parent_tree,
            next_key,
            id_tree
        ),
    ));
    TreeObjects {
        root,
        objects,
        kept,
    }
}

fn push_attributes(out: &mut String, attributes: &Attributes) {
    match attributes {
        Attributes::Direction(direction) => {
            out.push_str(cold!("/O /Layout /WritingMode "));
            out.push_str(match direction {
                Direction::Rtl => "/RlTb",
                Direction::Ltr => "/LrTb",
            });
        }
        Attributes::Placement { block, bbox } => {
            let placement = if *block { "Block" } else { "Inline" };
            push_parts(
                out,
                &[cold!("/O /Layout /Placement /"), placement, " /BBox "],
            );
            push_rect(out, *bbox);
        }
        Attributes::Cell {
            scope,
            columns,
            rows,
        } => {
            out.push_str("/O /Table");
            match scope {
                Some(HeaderScope::Column) => out.push_str(" /Scope /Column"),
                Some(HeaderScope::Row) => out.push_str(" /Scope /Row"),
                None => {}
            }
            for (name, span) in [(" /ColSpan ", *columns), (" /RowSpan ", *rows)] {
                if span > 1 {
                    out.push_str(name);
                    push_u64(out, span as u64);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use weavon_typeset::tags::Elem;

    fn elem(tag: &'static str, kids: Vec<Kid>) -> Elem {
        Elem {
            tag,
            parent: DOCUMENT,
            kids,
            alt: None,
            attributes: None,
        }
    }

    fn bodies(elems: Vec<Elem>) -> Vec<(u32, String)> {
        let document = elem("Document", (1..=elems.len()).map(Kid::Elem).collect());
        let mut parents = Vec::new();
        for (index, elem) in elems.iter().enumerate() {
            let contents = elem
                .kids
                .iter()
                .filter(|kid| matches!(kid, Kid::Mcid { .. }));
            parents.extend(contents.map(|_| index + 1));
        }
        let tree = StructTree {
            elems: std::iter::once(document).chain(elems).collect(),
            parents: vec![parents],
        };
        let mut next = 10;
        let mut alloc = || {
            next += 1;
            next
        };
        tree_objects(&tree, false, &mut alloc, &[5], &[]).objects
    }

    fn content(mcid: usize) -> Kid {
        Kid::Mcid { page: 0, mcid }
    }

    #[test]
    fn prunes_empty_elements() {
        let bodies = bodies(vec![
            elem("P", vec![content(0), content(1)]),
            elem("Div", Vec::new()),
        ]);
        let has = |text: &str| bodies.iter().any(|(_, body)| body.contains(text));
        assert!(has("/S /P /P 13 0 R /Pg 5 0 R /K [0 1] >>"), "{bodies:?}");
        assert!(!has("/S /Div"), "{bodies:?}");
        assert!(has("/Nums [ 0 [14 0 R 14 0 R]"), "{bodies:?}");
    }

    #[test]
    fn gives_each_note_an_id_in_a_sorted_id_tree() {
        let bodies = bodies((0..11).map(|n| elem("Note", vec![content(n)])).collect());
        let note = |n: usize| {
            bodies
                .iter()
                .find(|(_, body)| body.contains(&format!("/ID (note-{n})")))
                .map(|(id, _)| *id)
                .unwrap()
        };
        let root = &bodies.last().unwrap().1;
        let names: Vec<String> = ["1", "10", "11", "2", "3", "4", "5", "6", "7", "8", "9"]
            .iter()
            .map(|n| format!("(note-{n}) {} 0 R", note(n.parse().unwrap())))
            .collect();
        assert!(
            root.contains(&format!("/IDTree << /Names [{}] >>", names.join(" "))),
            "{root}"
        );
    }

    #[test]
    fn a_tree_without_notes_has_no_ids() {
        for (_, body) in bodies(vec![elem("P", vec![content(0)])]) {
            assert!(!body.contains("/ID") && !body.contains("/IDTree"), "{body}");
        }
    }

    #[test]
    fn writes_each_kind_of_attributes() {
        let cell = |scope, columns, rows| Attributes::Cell {
            scope,
            columns,
            rows,
        };
        let place = |block| Attributes::Placement {
            block,
            bbox: [1.0, 2.5, 30.126, 40.0],
        };
        for (attributes, expected) in [
            (
                Attributes::Direction(Direction::Rtl),
                "/O /Layout /WritingMode /RlTb",
            ),
            (
                Attributes::Direction(Direction::Ltr),
                "/O /Layout /WritingMode /LrTb",
            ),
            (
                place(true),
                "/O /Layout /Placement /Block /BBox [1 2.5 30.13 40]",
            ),
            (
                place(false),
                "/O /Layout /Placement /Inline /BBox [1 2.5 30.13 40]",
            ),
            (
                cell(Some(HeaderScope::Column), 1, 1),
                "/O /Table /Scope /Column",
            ),
            (
                cell(Some(HeaderScope::Row), 2, 3),
                "/O /Table /Scope /Row /ColSpan 2 /RowSpan 3",
            ),
            (cell(None, 1, 4), "/O /Table /RowSpan 4"),
        ] {
            let mut out = String::new();
            push_attributes(&mut out, &attributes);
            assert_eq!(out, expected);
        }
    }
}
