use super::{PackError, PackKind, PackManifest, fields::Object};
use crate::json::Json;

/// The purpose of a signed pack, independent of its container kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackProduct {
    /// OpenType or TrueType fonts.
    FontPack,
    /// A model whose proposed fields need confirmation.
    PerceptionFlatForms,
    /// A model for mathematical notation.
    PerceptionMathOcr,
    /// Rule files supplied by a publisher.
    UpstreamValidatorBundle,
    /// References to rule sets, without the publisher's files.
    DestinationDescriptor,
    /// A format plugin and its descriptor.
    WasmFormatPlugin,
    /// The native press or proof companion.
    NativeCompanion,
    /// TeX support files.
    TeXData,
    /// Colour profiles.
    IccData,
}

/// Where the host may use the files of a product.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackRuntime {
    /// The host reads data.
    Data,
    /// The WebAssembly sandbox runs a plugin.
    Wasm,
    /// A separate program reads a model file.
    Model,
    /// The host starts a verified program for its own target.
    Native,
}

impl PackProduct {
    /// The product name in the signed manifest.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::FontPack => "font-pack",
            Self::PerceptionFlatForms => "perception-flat-forms",
            Self::PerceptionMathOcr => "perception-math-ocr",
            Self::UpstreamValidatorBundle => "upstream-validator-bundle",
            Self::DestinationDescriptor => "destination-descriptor",
            Self::WasmFormatPlugin => "wasm-format-plugin",
            Self::NativeCompanion => "native-companion",
            Self::TeXData => "tex-data",
            Self::IccData => "icc-data",
        }
    }

    /// The runtime allowed to consume this product.
    pub const fn runtime(self) -> PackRuntime {
        match self {
            Self::FontPack
            | Self::UpstreamValidatorBundle
            | Self::DestinationDescriptor
            | Self::TeXData
            | Self::IccData => PackRuntime::Data,
            Self::PerceptionFlatForms | Self::PerceptionMathOcr => PackRuntime::Model,
            Self::WasmFormatPlugin => PackRuntime::Wasm,
            Self::NativeCompanion => PackRuntime::Native,
        }
    }

    /// The existing wire kind. A model contains data and no executable.
    pub const fn kind(self) -> PackKind {
        match self.runtime() {
            PackRuntime::Data | PackRuntime::Model => PackKind::Data,
            PackRuntime::Wasm => PackKind::Wasm,
            PackRuntime::Native => PackKind::Executable,
        }
    }

    fn accepts(self, path: &str, manifest: &PackManifest) -> bool {
        let allowed = |suffixes: &str| suffixes.split(' ').any(|suffix| path.ends_with(suffix));
        match self {
            Self::FontPack => allowed(".ttf .otf"),
            Self::PerceptionFlatForms | Self::PerceptionMathOcr => path.ends_with(".onnx"),
            Self::UpstreamValidatorBundle => allowed(".xsd .sch .xslt .xsl .xml"),
            Self::DestinationDescriptor => path == "destinations.json",
            Self::WasmFormatPlugin => path == "plugin.json" || path.ends_with(".wasm"),
            Self::NativeCompanion => {
                path == "companion.json" || Some(path) == manifest.companion_program()
            }
            Self::TeXData => {
                allowed(".tex .sty .cls .tfm .map .enc .def .cfg .fd .ltx .bst .bib .otf .ttf .pfb")
            }
            Self::IccData => allowed(".icc .icm"),
        }
    }
}

/// The purpose and inclusive host release range signed into the manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProductPolicy {
    /// The product to activate.
    pub product: PackProduct,
    min: [u32; 3],
    max: Option<[u32; 3]>,
}

fn invalid() -> PackError {
    PackError::InvalidManifest(
        cold!("The pack product, files or supported Weavon versions are invalid.").to_owned(),
    )
}

fn release(text: &str) -> Result<[u32; 3], PackError> {
    let mut components = text.split('.');
    let mut result = [0; 3];
    for part in &mut result {
        let s = components.next().ok_or_else(invalid)?;
        if s.len() > 1 && s.starts_with('0') || !s.bytes().all(|b| b.is_ascii_digit()) {
            return Err(invalid());
        }
        *part = s.parse().map_err(|_| invalid())?;
    }
    if components.next().is_some() {
        return Err(invalid());
    }
    Ok(result)
}

impl ProductPolicy {
    /// Create a policy for `min` through `max`. Omit `max` for an open upper bound.
    pub fn new(product: PackProduct, min: &str, max: Option<&str>) -> Result<Self, PackError> {
        let min = release(min)?;
        let max = max.map(release).transpose()?;
        if max.is_some_and(|end| end < min) {
            return Err(invalid());
        }
        Ok(Self { product, min, max })
    }

    pub(super) fn parse(object: &Object<'_>) -> Result<Option<Self>, PackError> {
        let product = object
            .optional_str("product")
            .map_err(PackError::InvalidManifest)?;
        let versions = object.optional("weavon_versions");
        let (product, versions) = match (product, versions) {
            (None, None) => return Ok(None),
            (Some(p), Some(v)) => (p, v),
            _ => return Err(invalid()),
        };
        use PackProduct::*;
        let product = [
            FontPack,
            PerceptionFlatForms,
            PerceptionMathOcr,
            UpstreamValidatorBundle,
            DestinationDescriptor,
            WasmFormatPlugin,
            NativeCompanion,
            TeXData,
            IccData,
        ]
        .into_iter()
        .find(|p| p.as_str() == product)
        .ok_or_else(invalid)?;
        let versions =
            Object::new(versions, "weavon_versions").map_err(PackError::InvalidManifest)?;
        versions
            .only(&["min", "max"])
            .map_err(PackError::InvalidManifest)?;
        Self::new(
            product,
            versions.str("min").map_err(PackError::InvalidManifest)?,
            versions
                .optional_str("max")
                .map_err(PackError::InvalidManifest)?,
        )
        .map(Some)
    }

    pub(super) fn fields(&self, fields: &mut Vec<(&'static str, Json)>) {
        let version = |[a, b, c]: [u32; 3]| Json::String(format!("{a}.{b}.{c}"));
        fields.push(("product", Json::string(self.product.as_str())));
        let mut range = vec![("min", version(self.min))];
        if let Some(max) = self.max {
            range.push(("max", version(max)));
        }
        fields.push(("weavon_versions", Json::Object(range)));
    }

    pub(super) fn check(&self, manifest: &PackManifest) -> Result<(), PackError> {
        if self.product.kind() != manifest.kind
            || manifest.files.is_empty()
            || manifest
                .files
                .iter()
                .any(|f| !self.product.accepts(&f.path, manifest))
        {
            return Err(invalid());
        }
        if self.product == PackProduct::NativeCompanion
            && (manifest.files.len() != 2
                || manifest.companion_program().is_none()
                || manifest.file("companion.json").is_none())
        {
            return Err(invalid());
        }
        Ok(())
    }
}

impl PackManifest {
    /// The single program permitted for the signed companion name and target.
    pub fn companion_program(&self) -> Option<&'static str> {
        if self.policy.as_ref()?.product != PackProduct::NativeCompanion {
            return None;
        }
        let windows = self.target.as_deref()?.contains("-windows-");
        match (self.name.as_str(), windows) {
            ("press", false) => Some("bin/weavon-press"),
            ("proof", false) => Some("bin/weavon-proof"),
            ("press", true) => Some("bin/weavon-press.exe"),
            ("proof", true) => Some("bin/weavon-proof.exe"),
            _ => None,
        }
    }

    /// Check the release, execution target and confirmation requirement before use.
    /// Older containers without a product retain their original wire rules.
    pub fn check_host(
        &self,
        version: &str,
        target: Option<&str>,
        interactive: bool,
    ) -> Result<(), PackError> {
        if self.kind == PackKind::Executable && self.target.as_deref() != target {
            return Err(PackError::InvalidTarget(self.kind));
        }
        if let Some(policy) = &self.policy {
            let version = release(version)?;
            if version < policy.min
                || policy.max.is_some_and(|end| version > end)
                || (!interactive && policy.product == PackProduct::PerceptionFlatForms)
            {
                return Err(invalid());
            }
        }
        Ok(())
    }
}

impl PackProduct {
    pub(super) fn check_bytes(
        self,
        source: &dyn crate::byte_source::ByteSource,
        file: &super::PackFileEntry,
        buffer: &mut [u8],
    ) -> Result<(), PackError> {
        let count = file.size.min(512) as usize;
        let head = &mut buffer[..count];
        source.read_exact_at(file.offset, head)?;
        if head.is_empty()
            || matches!(head, [0x80, 2..=5, ..])
            || (head.starts_with(b"PK\x03\x04") && head.windows(8).any(|name| name == b"data.pkl"))
        {
            return Err(invalid());
        }
        let text = head
            .strip_prefix(&[0xef, 0xbb, 0xbf])
            .unwrap_or(head)
            .trim_ascii_start();
        let ok = match self {
            Self::FontPack | Self::TeXData if file.path.ends_with(".ttf") => {
                head.starts_with(&[0, 1, 0, 0])
            }
            Self::FontPack | Self::TeXData if file.path.ends_with(".otf") => {
                head.starts_with(b"OTTO")
            }
            Self::FontPack => false,
            Self::IccData => {
                (128..=u64::from(u32::MAX)).contains(&file.size)
                    && head.get(36..40) == Some(b"acsp")
                    && head.get(..4) == Some(&(file.size as u32).to_be_bytes())
            }
            Self::UpstreamValidatorBundle => text.starts_with(b"<"),
            Self::DestinationDescriptor => text.starts_with(b"{"),
            Self::WasmFormatPlugin if file.path.ends_with(".wasm") => {
                head.starts_with(b"\0asm\x01\0\0\0")
            }
            Self::NativeCompanion if file.path.starts_with("bin/") => true,
            Self::WasmFormatPlugin | Self::NativeCompanion => text.starts_with(b"{"),
            Self::TeXData => true,
            Self::PerceptionFlatForms | Self::PerceptionMathOcr => {
                let size = usize::try_from(file.size).map_err(|_| invalid())?;
                let mut bytes = Vec::new();
                bytes.try_reserve_exact(size).map_err(|_| invalid())?;
                bytes.resize(size, 0);
                source.read_exact_at(file.offset, &mut bytes)?;
                check_onnx(&bytes).is_some()
            }
        };
        ok.then_some(()).ok_or_else(invalid)
    }
}

fn check_onnx(mut bytes: &[u8]) -> Option<()> {
    let mut ir_version = None;
    let mut graph = false;
    let mut imports = false;
    while !bytes.is_empty() {
        match protobuf_field(&mut bytes)? {
            (1, Field::Integer(version)) if ir_version.is_none() => {
                ir_version = Some(positive_version(version)?);
            }
            (7, Field::Bytes(graph_bytes)) if !graph => {
                check_graph(graph_bytes)?;
                graph = true;
            }
            (8, Field::Bytes(import)) => {
                check_import(import)?;
                imports = true;
            }
            (1 | 7 | 8, _) => return None,
            _ => {}
        }
    }
    (graph && imports == (ir_version? >= 3)).then_some(())
}

fn positive_version(version: u64) -> Option<i64> {
    i64::try_from(version).ok().filter(|v| *v > 0)
}

fn check_graph(mut bytes: &[u8]) -> Option<()> {
    let mut named = false;
    while !bytes.is_empty() {
        if let (2, value) = protobuf_field(&mut bytes)? {
            let Field::Bytes(name) = value else {
                return None;
            };
            named = !std::str::from_utf8(name).ok()?.is_empty();
        }
    }
    named.then_some(())
}

fn check_import(mut bytes: &[u8]) -> Option<()> {
    let mut version = None;
    while !bytes.is_empty() {
        match protobuf_field(&mut bytes)? {
            (1, Field::Bytes(domain)) => {
                std::str::from_utf8(domain).ok()?;
            }
            (2, Field::Integer(number)) => version = Some(positive_version(number)?),
            (1 | 2, _) => return None,
            _ => {}
        }
    }
    version.map(|_| ())
}

enum Field<'a> {
    Integer(u64),
    Bytes(&'a [u8]),
    Fixed,
}

fn protobuf_field<'a>(bytes: &mut &'a [u8]) -> Option<(u64, Field<'a>)> {
    let (tag, value) = varint(bytes)?;
    let number = tag >> 3;
    if !(1..1 << 29).contains(&number) {
        return None;
    }
    let (field, rest) = match tag & 7 {
        0 => {
            let (number, rest) = varint(value)?;
            (Field::Integer(number), rest)
        }
        1 => (Field::Fixed, value.get(8..)?),
        2 => {
            let (len, value) = varint(value)?;
            let (data, rest) = value.split_at_checked(usize::try_from(len).ok()?)?;
            (Field::Bytes(data), rest)
        }
        5 => (Field::Fixed, value.get(4..)?),
        _ => return None,
    };
    *bytes = rest;
    Some((number, field))
}

fn varint(bytes: &[u8]) -> Option<(u64, &[u8])> {
    let mut value = 0u64;
    for (index, byte) in bytes.iter().take(10).enumerate() {
        if index == 9 && *byte > 1 {
            return None;
        }
        value |= u64::from(byte & 0x7f) << (7 * index);
        if byte & 0x80 == 0 {
            return Some((value, &bytes[index + 1..]));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::byte_source::SliceSource;
    use crate::pack::test_support::{KEY_ID, data_pack, index_json, name, signer, verified_index};
    use crate::pack::{PackBuilder, PackLimits, verify_pack};

    fn checked(bytes: &[u8]) -> Result<PackManifest, PackError> {
        let index = verified_index(&index_json(1, &[]));
        verify_pack(&SliceSource(bytes), &index, None, &PackLimits::default())
            .map(|pack| pack.manifest().clone())
    }

    #[test]
    fn old_wire_and_signed_product_round_trip() {
        let old = checked(&data_pack("font", &[("old", b"old")])).unwrap();
        assert!(old.policy.is_none());
        assert!(!old.to_json().contains("weavon_versions"));
        let policy =
            ProductPolicy::new(PackProduct::NativeCompanion, "0.3.3", Some("0.4.0")).unwrap();
        let mut bytes = Vec::new();
        let target = "aarch64-apple-darwin";
        PackBuilder::new(name("press"), "1.0.0", PackKind::Executable, KEY_ID)
            .product(policy.clone())
            .target(target)
            .file("companion.json", "MIT", "", &SliceSource(b"{}"))
            .file("bin/weavon-press", "MIT", "", &SliceSource(b"program"))
            .write_to(&signer(), &mut bytes)
            .unwrap();
        let manifest = checked(&bytes).unwrap();
        assert_eq!(manifest.policy, Some(policy));
        assert_eq!(manifest.companion_program(), Some("bin/weavon-press"));
        for version in ["0.3.3", "0.4.0"] {
            manifest.check_host(version, Some(target), false).unwrap();
        }
        assert!(manifest.check_host("0.4.1", Some(target), false).is_err());
        assert!(manifest.check_host("0.3.2", Some(target), false).is_err());
        assert!(manifest.check_host("0.3.3", None, false).is_err());
        assert!(
            manifest
                .check_host("0.3.3", Some("x86_64-unknown-linux-gnu"), false)
                .is_err()
        );
    }

    #[test]
    fn onnx_skips_tensor_payloads_and_checks_nested_message_bounds() {
        use crate::byte_source::BoundedByteSource;
        use crate::pack::PackFileEntry;
        use crate::revision::Sha256Digest;

        let check = |bytes: &[u8], budget| {
            let source = BoundedByteSource::new(SliceSource(bytes), budget);
            let entry = PackFileEntry {
                path: "model.onnx".into(),
                size: bytes.len() as u64,
                offset: 0,
                sha256: Sha256Digest::of(&[]),
                licence: "MIT".into(),
                notice: String::new(),
            };
            PackProduct::PerceptionMathOcr.check_bytes(&source, &entry, &mut [0; 512])
        };
        let mut model = b"\x08\x03\x3a\x88\x80\x80\x02\x2a\x80\x80\x80\x02".to_vec();
        model.resize(model.len() + (4 << 20), 0);
        model.extend_from_slice(b"\x12\x01x\x42\x02\x10\x0b");
        check(&model, 16_384).unwrap();
        model.pop();
        assert!(check(&model, 16_384).is_err());
        let legacy = b"\x08\x02\x3a\x03\x12\x01x";
        check(legacy, 1024).unwrap();
        for tail in [
            &b"\x00"[..],
            b"\x0b",
            b"\x10\x80",
            b"\x22\x03x",
            b"\x08\x02",
            b"\x11abc",
            b"\x15x",
            b"\x80\x80\x80\x80\x10\x01",
            &[0xff; 10],
        ] {
            assert!(check(&[legacy, tail].concat(), 1024).is_err(), "{tail:?}");
        }
        for invalid in [
            &b"\x08\x02\x3a\x02\x12\x01x"[..],
            b"\x08\x02\x3a\x03\x12\x01\xff",
            b"\x08\x03\x3a\x03\x12\x01x\x42\x02\x10\x00",
        ] {
            assert!(check(invalid, 1024).is_err());
        }
    }

    #[test]
    fn typed_data_cannot_change_runtime_or_supply_publisher_files_as_descriptors() {
        use PackProduct::*;
        let check =
            |product: PackProduct, path: &str, data: &[u8]| -> Result<PackManifest, PackError> {
                let mut bytes = Vec::new();
                PackBuilder::new(name("data"), "1.0.0", PackKind::Data, KEY_ID)
                    .product(ProductPolicy::new(product, "0.3.3", None)?)
                    .file(path, "MIT", "", &SliceSource(data))
                    .write_to(&signer(), &mut bytes)?;
                checked(&bytes)
            };
        assert!(check(TeXData, "file.tex", b"ok").is_ok());
        assert!(check(IccData, "image.icc", b"fake").is_err());
        let mut icc = [0u8; 128];
        icc[3] = 128;
        icc[36..40].copy_from_slice(b"acsp");
        assert!(check(IccData, "image.icc", &icc).is_ok());
        assert!(check(NativeCompanion, "bin/weavon-press", b"app").is_err());
        assert!(check(DestinationDescriptor, "destinations.json", b"{}").is_ok());
        assert!(check(DestinationDescriptor, "rule.xsd", b"<schema/>").is_err());
        assert!(check(UpstreamValidatorBundle, "rule.xsd", b"<schema/>").is_ok());
        assert!(check(PerceptionFlatForms, "model.onnx", b"\x80\x03").is_err());
        let model = check(
            PerceptionFlatForms,
            "model.onnx",
            b"\x08\x02\x3a\x03\x12\x01x",
        )
        .unwrap();
        assert!(model.check_host("0.3.3", None, false).is_err());
        assert!(model.check_host("0.3.3", None, true).is_ok());
    }
}
