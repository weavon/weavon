use std::collections::BTreeMap;

use weavon_archive::zip::ArchiveWriter;
use weavon_plugin_sdk::Failure;

use super::manifest::encode_path;
use crate::digest::Algorithm;

/// A payload file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Payload<'b> {
    /// The path of the file in `data/`, for example `letters/1.pdf`.
    pub path: &'b str,
    /// The bytes of the file.
    pub bytes: &'b [u8],
}

/// Builds a bag of BagIt 1.0 with a payload manifest and a tag manifest for
/// each algorithm.
#[derive(Debug, Clone)]
pub struct BagBuilder<'b> {
    /// The name of the folder of the bag.
    pub name: &'b str,
    /// The labels and the values of `bag-info.txt`. The builder adds
    /// `Payload-Oxum`.
    pub info: Vec<(&'b str, &'b str)>,
    /// The algorithms. RFC 8493 recommends SHA-512.
    pub algorithms: Vec<Algorithm>,
    /// The payload files.
    pub payload: Vec<Payload<'b>>,
}

impl BagBuilder<'_> {
    /// Makes each file of the bag, by its path from the folder of the bag. A
    /// second call gives the same bytes.
    ///
    /// # Errors
    ///
    /// [`Failure::Malformed`] for a path with an empty part, `.`, `..`, `\`,
    /// `:`, or a zero byte, for two files with the same path, for no algorithm,
    /// for a label that is empty or has a colon, and for a label or a value
    /// with a line break.
    pub fn files(&self) -> Result<BTreeMap<String, Vec<u8>>, Failure> {
        let mut files = BTreeMap::new();
        for payload in &self.payload {
            let parts = payload.path.split('/');
            let is_valid = |part: &str| !matches!(part, "" | "." | "..");
            if !parts.into_iter().all(is_valid) || payload.path.contains(['\\', ':', '\0']) {
                return Err(Failure::Malformed);
            }
            let path = format!("data/{}", payload.path);
            if files.insert(path, payload.bytes.to_vec()).is_some() {
                return Err(Failure::Malformed);
            }
        }
        if self.algorithms.is_empty() {
            return Err(Failure::Malformed);
        }
        let bytes: usize = self.payload.iter().map(|payload| payload.bytes.len()).sum();
        let oxum = format!("{bytes}.{}", self.payload.len());
        let mut info = String::new();
        for (label, value) in self.info.iter().chain([&("Payload-Oxum", oxum.as_str())]) {
            let is_valid = !label.is_empty()
                && !label.contains([':', '\n', '\r'])
                && !value.contains(['\n', '\r']);
            if !is_valid {
                return Err(Failure::Malformed);
            }
            info.push_str(&format!("{label}: {value}\n"));
        }
        let mut tags = BTreeMap::from([
            (
                "bagit.txt".to_owned(),
                b"BagIt-Version: 1.0\nTag-File-Character-Encoding: UTF-8\n".to_vec(),
            ),
            ("bag-info.txt".to_owned(), info.into_bytes()),
        ]);
        for algorithm in &self.algorithms {
            let name = format!("manifest-{}.txt", algorithm.token());
            tags.insert(name, manifest(*algorithm, &files));
        }
        let tag_manifests: Vec<_> = self
            .algorithms
            .iter()
            .map(|algorithm| {
                let name = format!("tagmanifest-{}.txt", algorithm.token());
                (name, manifest(*algorithm, &tags))
            })
            .collect();
        files.extend(tags);
        files.extend(tag_manifests);
        Ok(files)
    }

    /// Writes the bag as a ZIP archive.
    ///
    /// # Errors
    ///
    /// The errors of [`BagBuilder::files`], and [`Failure::Malformed`] for a
    /// name of the bag that is not one folder, and [`Failure::Limit`] for an
    /// archive that is too large.
    pub fn zip(&self) -> Result<Vec<u8>, Failure> {
        if matches!(self.name, "" | "." | "..") || self.name.contains(['/', '\\', ':']) {
            return Err(Failure::Malformed);
        }
        let mut archive = ArchiveWriter::new();
        for (path, bytes) in self.files()? {
            archive
                .write_deflated(&format!("{}/{path}", self.name), &bytes)
                .map_err(|_| Failure::Malformed)?;
        }
        archive.finish().map_err(|_| Failure::Limit)
    }
}

fn manifest(algorithm: Algorithm, files: &BTreeMap<String, Vec<u8>>) -> Vec<u8> {
    let lines = files
        .iter()
        .map(|(path, bytes)| format!("{}  {}\n", algorithm.digest(bytes), encode_path(path)));
    lines.collect::<String>().into_bytes()
}
