pub(crate) const LETTER: &[u8] = include_bytes!("../data/letter.pdf");
pub(crate) const DOCX: &[u8] = include_bytes!("../data/paper.docx");
pub(crate) const PNG: &[u8] = include_bytes!("../data/rgb.png");
pub(crate) const JPEG: &[u8] = include_bytes!("../data/cmyk.jpg");
pub(crate) const TIFF: &[u8] = include_bytes!("../data/cmyk.tif");
pub(crate) const EPS: &[u8] = b"%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 0 0 360 216\n%%DocumentFonts: Helvetica\n1 0 0 0 setcmykcolor\n%%EOF\n";

pub(crate) fn pdf(boxes: &str, content: &str) -> Vec<u8> {
    format!("%PDF-1.7
1 0 obj << /Type /Catalog /Pages 2 0 R /StructTreeRoot << /ParentTree << /Nums [0 [<< /S /H1 >> << /S /P >>]] >> >> >> endobj
2 0 obj << /Type /Pages /Count 1 /Kids [3 0 R] /MediaBox [0 0 612 792] >> endobj
3 0 obj << /Type /Page /Parent 2 0 R {boxes} /StructParents 0 /Resources <<
 /Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> /F2 << /Type /Font /Subtype /Type1 /BaseFont /Courier >> >>
 /XObject << /Im 5 0 R >> >> /Contents 4 0 R >> endobj
4 0 obj << /Length {} >> stream
{content}
endstream
endobj
5 0 obj << /Type /XObject /Subtype /Image /Width 600 /Height 300 /BitsPerComponent 8 /ColorSpace [/ICCBased 6 0 R] /Length 0 >> stream

endstream
endobj
6 0 obj << /N 3 /Length 3 >> stream
rgb
endstream
endobj
trailer << /Root 1 0 R >>
%%EOF",content.len()).into_bytes()
}

pub(crate) const DRAW: &str = "/H1 << /MCID 0 >> BDC BT /F2 18 Tf 72 720 Td (Title) Tj ET EMC
/P << /MCID 1 >> BDC BT /F1 6 Tf 72 640 Td (Body) Tj ET EMC
q 144 0 0 72 200 300 cm /Im Do Q";
