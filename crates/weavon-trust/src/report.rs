use std::fmt;

use weavon_cos::ObjRef;

use crate::byte_range::{ByteRangeError, ValidByteRange};
use crate::crypto::{SignatureAlgorithm, VerifyError};
use crate::x509::{Certificate, PathError};

/// What a signature lets a user do after it (ISO 32000-2, Table 257). Each
/// step also permits the steps before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Permission {
    /// `/P 1`. No change of the document. Time stamps, validation data and
    /// metadata are not a change of the document.
    NoChange,
    /// `/P 2`. Fill form fields, and sign.
    FillForms,
    /// `/P 3`. Add annotations.
    Annotate,
}

impl Permission {
    /// Returns the permission of `/P`. The default of the entry is 2. A
    /// number that has no meaning permits nothing.
    pub(crate) fn from_number(number: Option<i64>) -> Self {
        match number {
            None | Some(2) => Permission::FillForms,
            Some(3) => Permission::Annotate,
            Some(_) => Permission::NoChange,
        }
    }

    pub(crate) fn number(self) -> i64 {
        match self {
            Permission::NoChange => 1,
            Permission::FillForms => 2,
            Permission::Annotate => 3,
        }
    }
}

/// The purpose of a signature.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SignatureKind {
    /// The signature of a person or an organization.
    Approval,
    /// A signature of the author, which limits the later changes.
    Certification(Permission),
    /// A time stamp of the document (ISO 32000-2, 12.8.5).
    Timestamp,
}

/// Whether the signature and the bytes that it signs belong together.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Integrity {
    /// The signed bytes are the ones that the owner of the certificate
    /// signed.
    Intact {
        /// The certificate of the signer.
        signer: Box<Certificate>,
        /// The algorithm of the signature.
        algorithm: SignatureAlgorithm,
        /// The time of a time stamp, in seconds after 1970-01-01T00:00:00Z.
        time: Option<i64>,
    },
    /// The signature does not belong to the bytes.
    Broken(BrokenReason),
    /// This crate cannot tell. Do not treat the signature as valid.
    Unverified(UnverifiedReason),
}

/// Why a signature is [`Integrity::Broken`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum BrokenReason {
    /// `/ByteRange` leaves out bytes other than the ones of `/Contents`.
    ByteRange(ByteRangeError),
    /// The signature dictionary has no `/Contents`, or it is not an object
    /// of its own with exactly one `/Contents` and one `/ByteRange`.
    Dictionary,
    /// `/Contents` has bytes after the signature that are not zero.
    Padding,
    /// The signed bytes changed.
    Digest,
    /// The signature does not match the key of its certificate.
    Signature,
    /// The certificate of the signer is not in the signature, or it is
    /// not the one that the signature names.
    Certificate,
    /// The key has no permission to make time stamps.
    TimestampKey,
}

/// Why a signature is [`Integrity::Unverified`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum UnverifiedReason {
    /// The format of `/SubFilter` is not supported.
    Format,
    /// `/Contents` is not a signature that this crate can read.
    Encoding,
    /// The verifier refused the algorithm or the key.
    Algorithm(VerifyError),
}

/// A kind of change that the rules for signed documents permit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum ChangeKind {
    /// Certificates and revocation data for a later check (`/DSS`), or the
    /// extension of ETSI EN 319 142-1 that permits them.
    ValidationData,
    /// The PDF version of the document, or its extensions.
    Version,
    /// The metadata of the document.
    Metadata,
    /// A time stamp of the document.
    Timestamp,
    /// A signature, or a field for one.
    Signature,
    /// The value of a form field.
    FieldValue,
    /// An annotation that hides no signed content.
    Annotation,
}

impl ChangeKind {
    /// Returns the smallest permission that permits the change.
    pub fn needs(self) -> Permission {
        match self {
            ChangeKind::ValidationData | ChangeKind::Metadata | ChangeKind::Timestamp => {
                Permission::NoChange
            }
            ChangeKind::Version | ChangeKind::Signature | ChangeKind::FieldValue => {
                Permission::FillForms
            }
            ChangeKind::Annotation => Permission::Annotate,
        }
    }
}

/// A change after the signature, with its place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub struct Change {
    /// The kind of the change.
    pub kind: ChangeKind,
    /// The changed object.
    pub object: Option<ObjRef>,
    /// The number of the page, from 1.
    pub page: Option<usize>,
}

/// The purpose of an attack that a [`FindingKind`] shows. The first three
/// are the classes of the shadow attacks on PDF signatures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AttackClass {
    /// The update removes or covers signed content.
    Hide,
    /// The update changes an object that signed content uses.
    Replace,
    /// The update puts new content in the place of signed content.
    HideAndReplace,
    /// The bytes after the signature are not a regular update.
    Structure,
    /// A signature forbids the change.
    Permission,
}

/// What an update did to a signed document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum FindingKind {
    /// The content of a page changed.
    PageContent,
    /// A box, the rotation or the unit of a page changed.
    PageBox,
    /// A page is gone, or the pages have a different order.
    PageRemoved,
    /// An annotation is gone, or it moved behind another one.
    AnnotationRemoved,
    /// A form field is gone.
    FieldRemoved,
    /// The layers changed (`/OCProperties`).
    Layers,
    /// The resources of a page changed, such as its fonts and its images.
    PageResources,
    /// The document has a new page.
    PageAdded,
    /// The page tree changed, but not the list of the pages.
    PageTree,
    /// A different entry of a page changed.
    PageEntry,
    /// The trailer names a different catalog.
    CatalogReplaced,
    /// An entry of the catalog changed that a reader uses, such as an action
    /// or a name.
    CatalogEntry,
    /// The structure tree changed, which a screen reader uses.
    StructureTree,
    /// An annotation that the signer saw changed.
    AnnotationChanged,
    /// The type of a new annotation is not one of the PDF standard, so a
    /// reader does not list it.
    AnnotationType,
    /// A new annotation or a new value covers signed content.
    Overlay,
    /// A new annotation has an action that runs a program, sends data or
    /// shows and hides content.
    Action,
    /// A form field changed in more than its value.
    FieldChanged,
    /// The document has a new form field that is not for a signature.
    FieldAdded,
    /// A form field shows a different value than it has, or a text that the
    /// check cannot read.
    FieldAppearance,
    /// A signature field that had a signature has a different value.
    SignatureReplaced,
    /// Data follows the end of the file, or an update has bytes that no
    /// reader uses.
    StrayBytes,
    /// The file does not continue the signed file with regular updates.
    NotAnUpdate,
    /// The signed file or its update is damaged, so each reader can
    /// show different content.
    Unreadable,
    /// An update shows different objects to old and to new readers.
    HybridUpdate,
    /// The signature permits no change of this kind.
    NotPermitted(ChangeKind),
    /// A signature locks the form field that changed.
    LockedField,
}

impl FindingKind {
    /// Returns the class of the finding.
    pub fn class(self) -> AttackClass {
        use FindingKind as Kind;
        match self {
            Kind::PageContent
            | Kind::PageBox
            | Kind::PageRemoved
            | Kind::AnnotationRemoved
            | Kind::FieldRemoved
            | Kind::Layers => AttackClass::Hide,
            Kind::PageResources
            | Kind::PageAdded
            | Kind::PageTree
            | Kind::PageEntry
            | Kind::CatalogReplaced
            | Kind::CatalogEntry
            | Kind::StructureTree => AttackClass::Replace,
            Kind::AnnotationChanged
            | Kind::AnnotationType
            | Kind::Overlay
            | Kind::Action
            | Kind::FieldChanged
            | Kind::FieldAdded
            | Kind::FieldAppearance
            | Kind::SignatureReplaced => AttackClass::HideAndReplace,
            Kind::StrayBytes | Kind::NotAnUpdate | Kind::Unreadable | Kind::HybridUpdate => {
                AttackClass::Structure
            }
            Kind::NotPermitted(_) | Kind::LockedField => AttackClass::Permission,
        }
    }
}

impl fmt::Display for FindingKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use FindingKind as Kind;
        const MESSAGES: &str = concat!(
            "the content of a page changed\n",
            "the size or the rotation of a page changed\n",
            "a page is gone or moved\n",
            "an annotation is gone or moved\n",
            "a form field is gone\n",
            "the layers changed\n",
            "the fonts, the images or other resources of a page changed\n",
            "the document has a new page\n",
            "the page tree changed\n",
            "an entry of a page changed\n",
            "the document has a new catalog\n",
            "an entry of the catalog changed\n",
            "the structure tree changed\n",
            "an annotation changed\n",
            "a new annotation has an unknown type\n",
            "new content covers signed content\n",
            "a new annotation has an action\n",
            "a form field changed in more than its value\n",
            "the document has a new form field\n",
            "a form field shows a different value than it has\n",
            "an earlier signature changed\n",
            "the file has bytes that belong to no object\n",
            "the file does not continue the signed file\n",
            "the signed file or its update is damaged\n",
            "an update differs between old and new readers\n",
            "a signature does not permit the change\n",
            "a signature locks the form field",
        );
        let index = match self {
            Kind::PageContent => 0,
            Kind::PageBox => 1,
            Kind::PageRemoved => 2,
            Kind::AnnotationRemoved => 3,
            Kind::FieldRemoved => 4,
            Kind::Layers => 5,
            Kind::PageResources => 6,
            Kind::PageAdded => 7,
            Kind::PageTree => 8,
            Kind::PageEntry => 9,
            Kind::CatalogReplaced => 10,
            Kind::CatalogEntry => 11,
            Kind::StructureTree => 12,
            Kind::AnnotationChanged => 13,
            Kind::AnnotationType => 14,
            Kind::Overlay => 15,
            Kind::Action => 16,
            Kind::FieldChanged => 17,
            Kind::FieldAdded => 18,
            Kind::FieldAppearance => 19,
            Kind::SignatureReplaced => 20,
            Kind::StrayBytes => 21,
            Kind::NotAnUpdate => 22,
            Kind::Unreadable => 23,
            Kind::HybridUpdate => 24,
            Kind::NotPermitted(_) => 25,
            Kind::LockedField => 26,
        };
        f.write_str(MESSAGES.split('\n').nth(index).unwrap_or_default())
    }
}

/// A sign of an attack after the signature, with its place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub struct Finding {
    /// What happened.
    pub kind: FindingKind,
    /// The changed object.
    pub object: Option<ObjRef>,
    /// The number of the page, from 1.
    pub page: Option<usize>,
}

/// The result for one signature.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Verdict {
    /// The signature is intact, and each later change is permitted and
    /// hides nothing.
    Valid,
    /// The signature is intact, but the document is not the one that the
    /// signer saw.
    Changed,
    /// The signature does not belong to the document.
    Broken,
    /// This crate cannot check the signature.
    Unverified,
}

/// What [`check_signatures`](crate::check_signatures) found for one
/// signature.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct SignatureReport {
    /// The full name of the signature field.
    pub field: String,
    /// The signature dictionary.
    pub object: Option<ObjRef>,
    /// The purpose of the signature.
    pub kind: SignatureKind,
    /// The signed bytes.
    pub range: Option<ValidByteRange>,
    /// Whether the signature belongs to the signed bytes.
    pub integrity: Integrity,
    /// Whether a trusted issuer stands behind the certificate. `None` when
    /// the options name no trusted issuer or the signature is not intact.
    pub trust: Option<Result<(), PathError>>,
    /// The signs of an attack after the signature.
    pub findings: Vec<Finding>,
    /// The permitted changes after the signature.
    pub changes: Vec<Change>,
}

impl SignatureReport {
    pub(crate) fn add(&mut self, kind: FindingKind) {
        self.findings.push(Finding {
            kind,
            object: None,
            page: None,
        });
    }

    /// Returns the result. It does not include [`SignatureReport::trust`],
    /// because a certificate can be trusted for one use and not for another.
    pub fn verdict(&self) -> Verdict {
        match &self.integrity {
            Integrity::Broken(_) => Verdict::Broken,
            _ if !self.findings.is_empty() => Verdict::Changed,
            Integrity::Unverified(_) => Verdict::Unverified,
            Integrity::Intact { .. } => Verdict::Valid,
        }
    }
}
