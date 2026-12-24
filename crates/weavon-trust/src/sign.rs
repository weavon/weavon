use weavon_core::byte_source::SliceSource;
use weavon_cos::{CosDoc, CosLimits, Dict, IncrementalWriter, Name, ObjRef, Object, PdfString};

use crate::asn1::{oid, write_pdf_time};
use crate::budget::{Budget, Step};
use crate::byte_range::{ContentsSpan, ValidByteRange};
use crate::check::CheckLimits;
use crate::cms::{CmsError, SignedData, signed_data};
use crate::crypto::{BuiltinVerifier, Curve, HashAlgorithm, KeyBackend, PublicKey, VerifyError};
use crate::error::{Result, TrustError};
use crate::form::{Field, catalog, fields};
use crate::lexer::only_value;
use crate::report::SignatureKind;
use crate::revision::strict;
use crate::x509::Certificate;

/// The number that holds the place of the offsets in `/ByteRange`. It has as
/// many digits as the largest offset of a cross-reference table.
const PLACEHOLDER: i64 = 9_999_999_999;
/// 9999-12-31T23:59:59Z, the last time that a date string can have.
const LAST_TIME: i64 = 253_402_300_799;
/// The bits of `/F` for an annotation that prints and does not move.
const PRINT_AND_LOCKED: i64 = 4 | 128;
/// The bits of `/SigFlags`. The document has signatures, and a writer must
/// only append to it.
const SIGNATURES_AND_APPEND_ONLY: i64 = 3;

/// A signature to put in a PDF file.
#[derive(Debug, Clone)]
pub struct SignatureDraft {
    /// The full name of the signature field. The file gets a new field with
    /// no area on its first page when it has no field with this name.
    pub field: String,
    /// The purpose of the signature.
    pub kind: SignatureKind,
    /// The time of the signature, in seconds after 1970-01-01T00:00:00Z.
    pub time: i64,
    /// The reason that `/Reason` gives.
    pub reason: Option<String>,
    /// The number of bytes to keep free for the signature. A signature with
    /// a time stamp or with long certificates needs more than the value that
    /// [`SignatureDraft::new`] sets.
    pub reserved_len: usize,
}

impl SignatureDraft {
    /// Returns the draft of an approval signature.
    pub fn new(field: impl Into<String>, time: i64) -> Self {
        SignatureDraft {
            field: field.into(),
            kind: SignatureKind::Approval,
            time,
            reason: None,
            reserved_len: 16_384,
        }
    }

    /// Appends an update to `file` with everything but the signature.
    ///
    /// # Errors
    ///
    /// [`TrustError::Refused`] when the field has a signature or is not a
    /// signature field, when a certification signature is not the first
    /// signature, when the name of a new field has a period in it, or when
    /// the time is out of range.
    /// [`TrustError::Cos`] when the file is damaged or passes a limit.
    pub fn prepare(&self, file: &[u8], limits: &CosLimits) -> Result<PreparedSignature> {
        if !(0..=LAST_TIME).contains(&self.time) {
            return Err(TrustError::Refused(
                "the time is not in the years 1970 to 9999",
            ));
        }
        let source = SliceSource(file);
        let doc = CosDoc::open(&source, strict(limits))?;
        let mut budget = Budget::new(CheckLimits::default().max_values);
        let update = self.update(&doc, &mut budget);
        let (updated, signature) = budget.explain(update)?;
        PreparedSignature::new(updated, signature, limits)
    }

    /// Returns the file with the update, and the reference of the signature.
    fn update(&self, doc: &CosDoc<'_>, budget: &mut Budget) -> Step<(Vec<u8>, ObjRef)> {
        let all = fields(doc, budget)?;
        let is_signed = |field: &Field| field.is(b"Sig") && field.value.is_some();
        let certifies = matches!(self.kind, SignatureKind::Certification(_));
        if certifies && all.iter().any(is_signed) {
            return Err(budget.fail(TrustError::Refused(
                "a certification signature must be the first signature",
            )));
        }
        let mut writer = budget.keep(IncrementalWriter::new(doc))?;
        let signature = writer.add_object(Object::Null);
        writer.set_object(signature, Object::Dict(self.dictionary(doc)));
        let mut catalog = catalog(doc, budget)?;
        let form_ref = catalog.get_ref(b"AcroForm");
        let mut form = budget.entries(doc, catalog.get(b"AcroForm"))?;
        match all.iter().find(|field| *field.name == *self.field) {
            Some(field) if is_signed(field) => {
                return Err(budget.fail(TrustError::Refused("the field has a signature")));
            }
            Some(field) if !field.is(b"Sig") => {
                let reason = "the field is not a signature field";
                return Err(budget.fail(TrustError::Refused(reason)));
            }
            Some(field) => {
                let mut dict = field.dict.clone();
                dict.insert("V", Object::Ref(signature));
                writer.set_object(field.r, Object::Dict(dict));
            }
            None => {
                let field = self.new_field(doc, &mut writer, signature, budget)?;
                let mut kids = budget.array(doc, form.get(b"Fields"))?;
                kids.push(Object::Ref(field));
                form.insert("Fields", Object::Array(kids));
            }
        }
        form.insert("SigFlags", Object::Int(SIGNATURES_AND_APPEND_ONLY));
        match form_ref {
            Some(r) => writer.set_object(r, Object::Dict(form)),
            None => {
                catalog.insert("AcroForm", Object::Dict(form));
            }
        }
        if certifies {
            let mut permissions = budget.entries(doc, catalog.get(b"Perms"))?;
            permissions.insert("DocMDP", Object::Ref(signature));
            catalog.insert("Perms", Object::Dict(permissions));
        }
        if let Some(root) = doc.root().filter(|_| certifies || form_ref.is_none()) {
            writer.set_object(root, Object::Dict(catalog));
        }
        let mut updated = Vec::new();
        budget.keep(writer.write_to(&mut updated))?;
        Ok((updated, signature))
    }

    fn dictionary(&self, doc: &CosDoc<'_>) -> Dict {
        let is_timestamp = self.kind == SignatureKind::Timestamp;
        let (kind, format) = match is_timestamp {
            true => ("DocTimeStamp", "ETSI.RFC3161"),
            false => ("Sig", "ETSI.CAdES.detached"),
        };
        let name = |name: &str| Object::Name(Name::from(name));
        let mut dict = Dict::new();
        dict.insert("Type", name(kind));
        dict.insert("Filter", name("Adobe.PPKLite"));
        dict.insert("SubFilter", name(format));
        let mut range = vec![Object::Int(0)];
        range.resize(4, Object::Int(PLACEHOLDER));
        dict.insert("ByteRange", Object::Array(range));
        let contents = PdfString::hex(vec![0; self.reserved_len]);
        dict.insert("Contents", Object::String(contents));
        if !is_timestamp {
            let time = PdfString::literal(write_pdf_time(self.time));
            dict.insert("M", Object::String(time));
        }
        if let Some(reason) = &self.reason {
            let units = reason.encode_utf16().flat_map(u16::to_be_bytes);
            let text: Vec<u8> = [0xFE, 0xFF].into_iter().chain(units).collect();
            dict.insert("Reason", Object::String(PdfString::literal(text)));
        }
        if let SignatureKind::Certification(permission) = self.kind {
            let mut parameters = Dict::new();
            parameters.insert("Type", name("TransformParams"));
            parameters.insert("P", Object::Int(permission.number()));
            parameters.insert("V", name("1.2"));
            let mut reference = Dict::new();
            reference.insert("Type", name("SigRef"));
            reference.insert("TransformMethod", name("DocMDP"));
            reference.insert("TransformParams", Object::Dict(parameters));
            if let Some(root) = doc.root() {
                reference.insert("Data", Object::Ref(root));
            }
            let references = vec![Object::Dict(reference)];
            dict.insert("Reference", Object::Array(references));
        }
        dict
    }

    fn new_field(
        &self,
        doc: &CosDoc<'_>,
        writer: &mut IncrementalWriter<'_, '_>,
        signature: ObjRef,
        budget: &mut Budget,
    ) -> Step<ObjRef> {
        if self.field.is_empty() || self.field.contains('.') {
            return Err(budget.fail(TrustError::Refused(
                "the name of a new field is empty or has a period in it",
            )));
        }
        let pages = budget.keep(doc.pages())?;
        let Some(page) = pages.first() else {
            return Err(budget.fail(TrustError::Refused("the file has no page")));
        };
        let mut field = Dict::new();
        field.insert("Type", Object::Name(Name::from("Annot")));
        field.insert("Subtype", Object::Name(Name::from("Widget")));
        field.insert("FT", Object::Name(Name::from("Sig")));
        let units = self.field.encode_utf16().flat_map(u16::to_be_bytes);
        let name: Vec<u8> = match self.field.is_ascii() {
            true => self.field.clone().into_bytes(),
            false => [0xFE, 0xFF].into_iter().chain(units).collect(),
        };
        field.insert("T", Object::String(PdfString::literal(name)));
        field.insert("V", Object::Ref(signature));
        field.insert("F", Object::Int(PRINT_AND_LOCKED));
        field.insert("P", Object::Ref(page.r));
        field.insert("Rect", Object::Array(vec![Object::Int(0); 4]));
        let field = writer.add_object(Object::Dict(field));
        let mut annotations = budget.array(doc, page.dict.get(b"Annots"))?;
        annotations.push(Object::Ref(field));
        let mut page_dict = page.dict.clone();
        page_dict.insert("Annots", Object::Array(annotations));
        writer.set_object(page.r, Object::Dict(page_dict));
        Ok(field)
    }
}

/// The rules for the key of a new signature.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct SigningPolicy {
    /// Permits a key on the curve P-256. The default is `false`, so a
    /// program must ask for a P-256 signature.
    pub allow_p256: bool,
}

/// A PDF file that is ready for the bytes of a signature.
#[derive(Debug, Clone)]
pub struct PreparedSignature {
    file: Vec<u8>,
    range: ValidByteRange,
}

impl PreparedSignature {
    fn new(mut file: Vec<u8>, signature: ObjRef, limits: &CosLimits) -> Result<Self> {
        let refused = TrustError::Refused("the signature dictionary has no place for a signature");
        let source = SliceSource(&file[..]);
        let doc = CosDoc::open(&source, strict(limits))?;
        let places = match doc.xref_entry(signature.num) {
            Some(weavon_cos::XrefEntry::InUse { offset, .. }) => {
                let place = |key: &[u8]| only_value(&file, offset as usize, key);
                place(b"Contents").zip(place(b"ByteRange"))
            }
            _ => None,
        };
        let Some((contents, byte_range)) = places else {
            return Err(refused);
        };
        let span = ContentsSpan::of_hex_string(contents.start as u64, &file[contents.clone()]);
        let len = file.len() as u64;
        let (start, end) = (contents.start as i64, contents.end as i64);
        let numbers = [0, start, end, len as i64 - end];
        let range = span.and_then(|span| ValidByteRange::new(numbers, len, span).ok());
        let Some(range) = range else {
            return Err(refused);
        };
        let [a, b, c, d] = numbers;
        let text = format!("[{a} {b} {c} {d}]");
        if text.len() > byte_range.len() {
            return Err(refused);
        }
        let place = &mut file[byte_range];
        place.fill(b' ');
        place[..text.len()].copy_from_slice(text.as_bytes());
        Ok(PreparedSignature { file, range })
    }

    /// Returns the range of the bytes to sign.
    pub fn range(&self) -> ValidByteRange {
        self.range
    }

    /// Returns the digest of the bytes to sign, for a service that makes the
    /// CMS signature or the time stamp itself.
    pub fn digest(&self, hash: HashAlgorithm) -> Vec<u8> {
        hash.digest(&self.message())
    }

    fn message(&self) -> Vec<u8> {
        self.range
            .ranges()
            .map(|part| &self.file[part.start as usize..part.end as usize])
            .concat()
    }

    /// Signs with `key`, and returns the signed file. The signature is CMS
    /// with the certificates of the key (ETSI EN 319 142-1, level B-B).
    ///
    /// # Errors
    ///
    /// [`TrustError::Refused`] when the key has no certificate, when `policy`
    /// does not permit the key, when [`BuiltinVerifier`] does not support the
    /// key, when the certificate does not belong to the key, when an RSA key
    /// has less than 2048 bits, or when the signature is longer than
    /// [`SignatureDraft::reserved_len`]. [`TrustError::Der`] when the
    /// certificate is not valid DER. [`TrustError::Key`] when the key cannot
    /// sign.
    pub fn sign(self, key: &dyn KeyBackend, policy: SigningPolicy) -> Result<Vec<u8>> {
        let own = key
            .certificates()
            .first()
            .ok_or(TrustError::Refused("the key has no certificate"))?;
        let own = Certificate::from_der(own)?;
        let unknown_key = TrustError::Refused("the type of the key is not supported");
        if matches!(own.public_key(), PublicKey::Other(_)) {
            return Err(unknown_key);
        }
        let is_p256 = matches!(
            own.public_key(),
            PublicKey::Ecdsa {
                curve: Curve::P256,
                ..
            }
        );
        if is_p256 && !policy.allow_p256 {
            return Err(TrustError::Refused("the policy does not permit P-256"));
        }
        let wrong_key = TrustError::Refused("the certificate does not belong to the key");
        if !key.algorithm().fits(own.public_key()) {
            return Err(wrong_key);
        }
        let message = self.message();
        let digest = key.algorithm().hash().digest(&message);
        let signature = signed_data(key, &own, &digest)?;
        let checked =
            SignedData::from_der(&signature)?.verify(oid::DATA, &message, &BuiltinVerifier);
        match checked {
            Ok(_) => self.embed(&signature),
            Err(CmsError::Verify(VerifyError::Unsupported)) => Err(unknown_key),
            Err(CmsError::Verify(VerifyError::WeakKey)) => {
                Err(TrustError::Refused("the key is too short"))
            }
            Err(_) => Err(wrong_key),
        }
    }

    /// Puts a DER signature or a DER time stamp of an external service in
    /// the file, and returns the file.
    ///
    /// # Errors
    ///
    /// [`TrustError::Refused`] when `signature` is longer than
    /// [`SignatureDraft::reserved_len`].
    pub fn embed(mut self, signature: &[u8]) -> Result<Vec<u8>> {
        let contents = self.range.contents();
        let digits = contents.start() as usize + 1..contents.end() as usize - 1;
        if 2 * signature.len() > digits.len() {
            return Err(TrustError::Refused(
                "the signature is longer than reserved_len",
            ));
        }
        for (pair, byte) in self.file[digits]
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .zip(signature)
        {
            pair.copy_from_slice(format!("{byte:02x}").as_bytes());
        }
        Ok(self.file)
    }
}
