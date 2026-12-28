//! Message digests of the fixity checks, and the budget of their fuel.

mod md5;

use std::fmt;

use weavon_archive::media::sha1_hex;
use weavon_core::pack::{Sha512Hasher, sha384};
use weavon_core::shared::Sha256Hasher;
use weavon_plugin_kit::work::{Work, check_fuel};
use weavon_plugin_sdk::{Failure, Input, has_room};

/// A digest algorithm.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Algorithm {
    /// MD5 (RFC 1321). Old packages use it. It does not protect against a
    /// change on purpose.
    Md5,
    /// SHA-1 (FIPS 180-4). It does not protect against a change on purpose.
    Sha1,
    /// SHA-256 (FIPS 180-4).
    Sha256,
    /// SHA-384 (FIPS 180-4).
    Sha384,
    /// SHA-512 (FIPS 180-4).
    Sha512,
}

impl Algorithm {
    /// Each algorithm, the strongest first.
    pub const ALL: [Algorithm; 5] = [
        Algorithm::Sha512,
        Algorithm::Sha384,
        Algorithm::Sha256,
        Algorithm::Sha1,
        Algorithm::Md5,
    ];

    /// The name of the algorithm, for example `SHA-256`.
    pub const fn name(self) -> &'static str {
        match self {
            Algorithm::Md5 => "MD5",
            Algorithm::Sha1 => "SHA-1",
            Algorithm::Sha256 => "SHA-256",
            Algorithm::Sha384 => "SHA-384",
            Algorithm::Sha512 => "SHA-512",
        }
    }

    /// The name in a file name or an identifier, for example `sha256`.
    pub const fn token(self) -> &'static str {
        match self {
            Algorithm::Md5 => "md5",
            Algorithm::Sha1 => "sha1",
            Algorithm::Sha256 => "sha256",
            Algorithm::Sha384 => "sha384",
            Algorithm::Sha512 => "sha512",
        }
    }

    /// Finds an algorithm by its name, with no regard to case, spaces,
    /// hyphens, and underscores.
    pub fn from_name(name: &str) -> Option<Algorithm> {
        let is_name = |known: &str| {
            let letters = name.chars().filter(|c| !matches!(c, '-' | '_' | ' '));
            letters.map(|c| c.to_ascii_lowercase()).eq(known.chars())
        };
        Self::ALL.into_iter().find(|known| is_name(known.token()))
    }

    /// The length of the digest in bytes.
    pub const fn digest_len(self) -> usize {
        match self {
            Algorithm::Md5 => 16,
            Algorithm::Sha1 => 20,
            Algorithm::Sha256 => 32,
            Algorithm::Sha384 => 48,
            Algorithm::Sha512 => 64,
        }
    }

    /// The algorithm with a digest of `len` bytes.
    pub fn from_len(len: usize) -> Option<Algorithm> {
        Self::ALL
            .into_iter()
            .find(|known| known.digest_len() == len)
    }

    /// The digest of `bytes`.
    pub fn digest(self, bytes: &[u8]) -> Digest {
        let mut hasher = self.hasher();
        hasher.update(bytes);
        hasher.finish()
    }

    pub(crate) fn hasher(self) -> Hasher {
        match self {
            Algorithm::Md5 | Algorithm::Sha1 | Algorithm::Sha384 => {
                Hasher::Buffered(self, Vec::new())
            }
            Algorithm::Sha256 => Hasher::Sha256(Sha256Hasher::new()),
            Algorithm::Sha512 => Hasher::Sha512(Sha512Hasher::new()),
        }
    }

    /// The measured fuel units that one byte uses in the plugin host. It has
    /// the read of the byte and the digest.
    const fn fuel_per_byte(self) -> u64 {
        match self {
            Algorithm::Md5 => 82,
            Algorithm::Sha1 => 131,
            Algorithm::Sha256 => 142,
            Algorithm::Sha384 | Algorithm::Sha512 => 99,
        }
    }

    fn fuel(self, bytes: u64) -> u64 {
        const PADDING: u64 = 256;
        bytes
            .saturating_add(PADDING)
            .saturating_mul(self.fuel_per_byte())
    }
}

pub(crate) enum Hasher {
    Sha256(Sha256Hasher),
    Sha512(Sha512Hasher),
    Buffered(Algorithm, Vec<u8>),
}

impl Hasher {
    pub(crate) fn update(&mut self, bytes: &[u8]) {
        match self {
            Hasher::Sha256(hasher) => hasher.update(bytes),
            Hasher::Sha512(hasher) => hasher.update(bytes),
            Hasher::Buffered(_, all) => {
                if has_room(all.try_reserve(bytes.len())) {
                    all.extend(bytes);
                }
            }
        }
    }

    pub(crate) fn finish(self) -> Digest {
        Digest(match self {
            Hasher::Sha256(hasher) => hasher.finish().to_vec(),
            Hasher::Sha512(hasher) => hasher.finish().to_vec(),
            Hasher::Buffered(Algorithm::Sha384, all) => sha384(&all).to_vec(),
            Hasher::Buffered(Algorithm::Sha1, all) => unhex(&sha1_hex(&all)).unwrap_or_default(),
            Hasher::Buffered(_, all) => md5::md5(&all).to_vec(),
        })
    }
}

/// The bytes of a digest. It shows as lowercase hexadecimal digits.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Digest(pub Vec<u8>);

impl Digest {
    /// Reads hexadecimal digits in uppercase or lowercase.
    pub fn from_hex(text: &str) -> Option<Digest> {
        unhex(text).map(Digest)
    }
}

impl fmt::Display for Digest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    let digit = |byte: u8| match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    };
    let (pairs, []) = text.as_bytes().as_chunks::<2>() else {
        return None;
    };
    let mut bytes = Vec::with_capacity(pairs.len());
    for [high, low] in pairs {
        bytes.push(digit(*high)? << 4 | digit(*low)?);
    }
    Some(bytes)
}

const SHORT_BYTES: u64 = 8 << 10;

/// The part of the measured `fuel` that a step with output takes from the budget.
/// The measured fuel is that of the largest step, and a usual step uses less. The
/// writer of the output also asks the host for the fuel that is left.
fn part_of_output(fuel: u64) -> u64 {
    fuel / 20 * 9
}

/// The fuel that one run can use. A digest that does not fit is
/// [`Level::NotChecked`], and a different step that does not fit ends the run
/// with [`Failure::Limit`]. A clone uses the same fuel.
///
/// [`Level::NotChecked`]: crate::finding::Level::NotChecked
#[derive(Debug, Clone)]
pub struct Budget {
    work: Work,
    /// The fuel of `work` that steps with output used. It does not decrease the
    /// fuel for digests, because `reserved` has the fuel of the output.
    output: u64,
    /// The fuel that is not for a digest.
    reserved: u64,
    /// The fuel that the earlier digests took.
    digested: u64,
    /// The fuel that the host must still have after a digest, for the later steps.
    after_digests: u64,
    /// The fuel that new digests can use.
    digests: u64,
    kept_for_short: u64,
}

impl Budget {
    /// The budget of the run of `input`. It scales with the fuel of the host.
    pub fn plugin(input: &Input) -> Budget {
        Budget::new(input.scale(22_000_000))
    }

    /// The budget of a run that reads Content Credentials. Each cost of such a
    /// run is at least one tenth above the measured fuel, so this budget can be
    /// above the limit of the host.
    pub(crate) fn credentials(input: &Input) -> Budget {
        const ABOVE_LIMIT: u64 = 4_000_000;
        Budget {
            digests: input.scale(22_000_000),
            ..Budget::new(input.scale(22_000_000) + ABOVE_LIMIT)
        }
    }

    /// A budget with no limit, for a native program that has no fuel limit.
    pub fn unlimited() -> Budget {
        Budget::new(u64::MAX)
    }

    fn new(fuel: u64) -> Budget {
        Budget {
            work: Work::new(fuel),
            output: 0,
            reserved: 0,
            digested: 0,
            after_digests: 0,
            digests: fuel,
            kept_for_short: 0,
        }
    }

    pub(crate) fn work(&self) -> &Work {
        &self.work
    }

    /// Takes `fuel` for a different part of the run, such as the output. The
    /// run does not stop when the budget is too small.
    pub(crate) fn reserve(&mut self, fuel: u64) {
        self.reserved = self.reserved.saturating_add(fuel);
        self.keep_after_digests(fuel);
    }

    /// Tells that a step after the digests uses `fuel`, which the budget does not
    /// lose here.
    pub(crate) fn keep_after_digests(&mut self, fuel: u64) {
        self.after_digests = self.after_digests.saturating_add(fuel);
    }

    /// Takes `fuel` for a step that gives output. The budget loses only a part of
    /// `fuel`, but the host must have all of it.
    pub(crate) fn spend_output(&mut self, fuel: u64) -> Result<(), Failure> {
        check_fuel(fuel)?;
        let part = part_of_output(fuel);
        self.work.spend(1, part)?;
        self.output += part;
        Ok(())
    }

    /// Tells that a step which took `fuel` from [`Budget::work`] gave output.
    pub(crate) fn gave_output(&mut self, fuel: u64) {
        let part = part_of_output(fuel);
        self.work.give_back(fuel - part);
        self.output += part;
    }

    /// The fuel that the digests and the reserves leave.
    fn left(&self) -> u64 {
        let left = self.work.left().saturating_add(self.output);
        left.saturating_sub(self.reserved.saturating_add(self.digested))
    }

    /// Takes `fuel` for a step that the run cannot leave out.
    pub(crate) fn need(&mut self, fuel: u64) -> Result<(), Failure> {
        if fuel > self.left() {
            return Err(Failure::Limit);
        }
        check_fuel(fuel)?;
        self.reserve(fuel);
        Ok(())
    }

    pub(crate) fn keep_for_short(&mut self, lens: impl Iterator<Item = u64>) {
        let short = lens.filter(|&len| len <= SHORT_BYTES);
        self.kept_for_short = short.map(|len| Algorithm::Sha256.fuel(len)).sum();
    }

    /// Takes the fuel of one digest of `bytes` bytes. It gives `false`, and
    /// takes nothing, when the budget is too small.
    pub fn take(&mut self, algorithm: Algorithm, bytes: u64) -> bool {
        self.take_after(0, algorithm, bytes)
    }

    /// Takes the fuel of one digest as [`Budget::take`] does. The host must also have
    /// the fuel `read` to get the bytes, which the budget does not lose here.
    pub(crate) fn take_after(&mut self, read: u64, algorithm: Algorithm, bytes: u64) -> bool {
        let fuel = algorithm.fuel(bytes);
        let is_short = bytes <= SHORT_BYTES;
        let kept = if is_short { 0 } else { self.kept_for_short };
        let fits = self.left().min(self.digests) >= fuel.saturating_add(kept)
            && check_fuel(read.saturating_add(fuel).saturating_add(self.after_digests)).is_ok();
        if fits {
            self.digested += fuel;
            self.digests -= fuel;
            if is_short {
                self.kept_for_short = self.kept_for_short.saturating_sub(fuel);
            }
        }
        fits
    }
}
