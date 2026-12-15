use weavon_core::locator::PageNo;
use weavon_cos::{CosErrorKind, CosValue};

use crate::fixture::{Pdf, classic, id, open};

#[test]
fn a_page_inherits_the_media_box_and_keeps_its_own_entries() {
    let bytes = classic();
    let mut document = open(&bytes);
    assert_eq!(document.page_count().unwrap(), 1);
    let page = document.page(0).unwrap();
    assert_eq!(page.obj_id, id(3));
    assert_eq!(page.index, 0);
    assert_eq!(page.media_box, Some([0.0, 0.0, 612.0, 792.0]));
    assert_eq!(page.crop_box, None);
    assert_eq!(page.rotate, 0);
    assert_eq!(page.contents, [id(4)]);
    assert!(page.resources.unwrap().contains_key(&b"Font"[..]));
    assert_eq!(page.dict.get(&b"Parent"[..]), Some(&CosValue::Ref(id(2))));
    assert_eq!(
        document.page_by_no(PageNo::new(1).unwrap()).unwrap().obj_id,
        id(3)
    );
    assert_eq!(document.page(1).unwrap_err().kind(), CosErrorKind::NotFound);
}

fn nested(count_of_node_4: &str) -> Vec<u8> {
    let mut pdf = Pdf::new();
    pdf.object(1, "<< /Type /Catalog /Pages 2 0 R >>")
        .object(
            2,
            "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 4 /Rotate 90 /MediaBox [0 0 100 200] >>",
        )
        .object(
            3,
            "<< /Type /Pages /Kids [10 0 R 11 0 R] /Count 2 /CropBox 6 0 R >>",
        )
        .object(
            4,
            format!(
                "<< /Type /Pages /Kids [12 0 R 5 0 R] {count_of_node_4} /Resources << /X 1 >> >>"
            ),
        )
        .object(5, "<< /Kids [13 0 R] /Count 1 /Rotate 180 >>")
        .object(6, "[1 2 3 4]")
        .object(7, "[8 0 R 9 0 R]")
        .object(
            10,
            "<< /Type /Page /Parent 3 0 R /Contents [8 0 R 9 0 R] >>",
        )
        .object(
            11,
            "<< /Type /Page /Parent 3 0 R /Contents 7 0 R /MediaBox [0 0 50 50] >>",
        )
        .object(12, "<< /Type /Page /Parent 4 0 R >>")
        .object(13, "<< /Parent 5 0 R /Rotate -90 >>");
    let rows = pdf.rows();
    pdf.table(&rows, "/Size 14 /Root 1 0 R");
    pdf.bytes
}

#[test]
fn each_page_of_a_nested_tree_has_its_inherited_attributes() {
    let bytes = nested("/Count 2");
    let mut document = open(&bytes);
    assert_eq!(document.page_count().unwrap(), 4);
    let pages: Vec<_> = (0..4).map(|index| document.page(index).unwrap()).collect();
    assert_eq!(
        pages.iter().map(|page| page.obj_id).collect::<Vec<_>>(),
        [id(10), id(11), id(12), id(13)]
    );
    assert_eq!(pages[0].crop_box, Some([1.0, 2.0, 3.0, 4.0]));
    assert_eq!(pages[0].media_box, Some([0.0, 0.0, 100.0, 200.0]));
    assert_eq!(pages[0].contents, [id(8), id(9)]);
    assert_eq!(pages[1].media_box, Some([0.0, 0.0, 50.0, 50.0]));
    assert_eq!(pages[1].contents, [id(8), id(9)]);
    assert_eq!(pages[2].rotate, 90);
    assert!(pages[2].contents.is_empty());
    assert!(pages[2].resources.as_ref().unwrap().contains_key(&b"X"[..]));
    assert_eq!(pages[2].crop_box, None);
    assert_eq!(pages[3].rotate, -90);
    assert!(pages[3].resources.is_some());
}

#[test]
fn a_node_with_no_count_has_its_pages_counted() {
    let bytes = nested("");
    let mut document = open(&bytes);
    assert_eq!(document.page(3).unwrap().obj_id, id(13));
    assert_eq!(document.page(2).unwrap().obj_id, id(12));
    assert_eq!(document.page(4).unwrap_err().kind(), CosErrorKind::NotFound);
}

#[test]
fn a_root_with_no_count_counts_its_leaves() {
    let mut pdf = Pdf::new();
    pdf.object(1, "<< /Type /Catalog /Pages 2 0 R >>")
        .object(2, "<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R] >>")
        .object(3, "<< /Type /Page >>")
        .object(4, "<< /Type /Page >>")
        .object(5, "<< /Type /Page >>");
    let rows = pdf.rows();
    pdf.table(&rows, "/Size 6 /Root 1 0 R");
    assert_eq!(open(&pdf.bytes).page_count().unwrap(), 3);
}

#[test]
fn a_kid_that_is_not_a_page_node_is_malformed() {
    let mut pdf = Pdf::new();
    pdf.object(1, "<< /Type /Catalog /Pages 2 0 R >>")
        .object(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>")
        .object(3, "<< /Type /Font >>");
    let rows = pdf.rows();
    pdf.table(&rows, "/Size 4 /Root 1 0 R");
    assert_eq!(
        open(&pdf.bytes).page(0).unwrap_err().kind(),
        CosErrorKind::Malformed
    );
}
