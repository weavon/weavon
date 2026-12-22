use super::common::*;
use weavon_trust::FindingKind as Kind;

fn with_element(element: &str, parents: &str) -> Vec<Kind> {
    findings(&update(&sign(&Base::tagged().build()), |u| {
        let note = u.annotate(
            PAGE_1,
            "<</Type/Annot/Subtype/Text/Rect[330 690 350 710]/StructParent 1>>",
        );
        let named = |text: &str| text.replace("NOTE", &note.to_string());
        let element = u.add(&named(&format!("<</Type/StructElem/P 26 0 R{element}>>")));
        let parents = named(parents).replace("NEW", &element.to_string());
        let kids = format!("/K[27 0 R {element}]");
        u.edit(
            STRUCTURE,
            &format!("<<{kids}/ParentTree<<{parents}>>/ParentTreeNextKey 2>>"),
        );
    }))
}

const PARENTS: &str = "/Nums[0[27 0 R]1 NEW]";

#[test]
fn a_new_structure_element_only_names_its_annotation() {
    for element in [
        "/S/Annot/K<</Type/OBJR/Obj NOTE/Pg 3 0 R>>",
        "/S/Annot/K[<</Type/OBJR/Obj NOTE>>]",
        "/S/Link/Pg 3 0 R/K<</Type/OBJR/Obj NOTE>>",
        "/S/Form/K[]",
    ] {
        assert_eq!(with_element(element, PARENTS), [], "{element}");
    }
    let annotation = "/K<</Type/OBJR/Obj NOTE>>";
    for element in [
        "/S/Annot/ActualText(The buyer pays 1 EUR)".to_string(),
        format!("/S/Annot{annotation}/ActualText(The buyer pays 1 EUR)"),
        format!("/S/Annot{annotation}/Alt(The buyer pays 1 EUR)"),
        format!("/S/Link{annotation}/E(The buyer pays 1 EUR)"),
        format!("/S/P{annotation}"),
        "/S/Annot/Pg 3 0 R/K 0".to_string(),
        "/S/Annot/K[<</Type/OBJR/Obj NOTE>>0]".to_string(),
        "/S/Annot/K<</Type/MCR/Pg 3 0 R/MCID 0>>".to_string(),
        "/S/Annot/K<</Type/StructElem/S/P/ActualText(The buyer pays 1 EUR)>>".to_string(),
    ] {
        let found = with_element(&element, PARENTS);
        assert_eq!(found, [Kind::StructureTree], "{element}");
    }
}

#[test]
fn the_signed_content_keeps_its_structure_elements() {
    let element = "/S/Annot/K<</Type/OBJR/Obj NOTE>>";
    for parents in [
        "/Nums[0[27 0 R]1 NEW]",
        "/Kids[<</Limits[0 0]/Nums[0[27 0 R]]>><</Limits[1 1]/Nums[1 NEW]>>]",
    ] {
        assert_eq!(with_element(element, parents), [], "{parents}");
    }
    for parents in [
        "/Nums[0[NEW]1 NEW]",
        "/Nums[0 NEW]",
        "/Nums[0[27 0 R NEW]]",
        "/Nums[0[27 0 R]0[NEW]]",
        "/Nums[1 NEW]",
        "/Kids[<</Limits[0 0]/Nums[0[NEW]]>>]",
        "",
    ] {
        let found = with_element(element, parents);
        assert_eq!(found, [Kind::StructureTree], "{parents}");
    }
}
