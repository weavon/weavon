use super::*;
use core::ops::Range;
use weavon_disclose::Unit;
use weavon_zk::origin::multipage as multi;

#[derive(Clone, Copy)]
enum Layout {
    Full,
    Short,
    Minimum,
}

#[derive(Clone, Copy)]
pub struct Document {
    pub pdf: &'static [u8],
    pub key: &'static [u8],
    pub policy: &'static [u8],
    pub pages: u32,
    pub first_mask: &'static str,
    layout: Layout,
}
macro_rules! document {
    ($alg:literal,$suffix:expr,$pages:literal) => {
        Document {
            pdf: include_bytes!(concat!("../fixtures/multi-", $alg, "-", $suffix, ".pdf")),
            key: include_bytes!(concat!("../fixtures/multi-", $alg, ".der")),
            policy: include_bytes!(concat!("../fixtures/multi-", $alg, "-", $suffix, ".policy")),
            pages: $pages,
            first_mask: "Azalea",
            layout: Layout::Full,
        }
    };
}
macro_rules! minimum {
    ($page:literal) => {
        Document {
            first_mask: "ABCDEFGHIJKLMNOPQRSTUVWX",
            layout: Layout::Minimum,
            ..document!("ed-min", stringify!($page), $page)
        }
    };
}

pub const DOCS: [Document; 15] = [
    document!("ed", "4", 4),
    document!("ed", "8", 8),
    document!("rsa", "4", 4),
    document!("rsa", "8", 8),
    document!("pss", "4", 4),
    document!("pss", "8", 8),
    document!("ed", "1", 1),
    document!("rsa", "1", 1),
    document!("pss", "1", 1),
    Document {
        first_mask: "Hyacinth",
        ..document!("ed", "pair", 8)
    },
    Document {
        layout: Layout::Short,
        ..document!("ed", "short", 3)
    },
    minimum!(2),
    minimum!(5),
    minimum!(6),
    minimum!(7),
];

pub const MASKS: [MaskId; 3] = [MaskId("m_1"), MaskId("m_2"), MaskId("m_3")];
impl Document {
    pub fn tape(self) -> Tape {
        let mut bytes = vec![0; multi::WITNESS_BYTES];
        bytes[..4].copy_from_slice(&(self.pdf.len() as u32).to_be_bytes());
        bytes[4..4 + self.pdf.len()].copy_from_slice(self.pdf);
        bytes[4 + multi::SOURCE_BYTES..].copy_from_slice(&SEED);
        Tape(bytes)
    }
    pub fn units(self) -> Vec<Unit<'static>> {
        let words: &[&'static str] = match self.layout {
            Layout::Full => &[
                "Record",
                self.first_mask,
                "Sender",
                "",
                "Account",
                "Orchid",
                "Amount",
                "Copper",
                "Contact",
                "Iris",
                "Region",
                "Linden",
                "Notes",
                "",
                "Status",
                "Final",
            ],
            Layout::Short => &[
                "Record",
                self.first_mask,
                "Sender",
                "Account",
                "Orchid",
                "Amount",
                "Copper",
                "Contact",
                "Region",
                "Linden",
                "Notes",
                "",
                "Status",
                "Final",
            ],
            Layout::Minimum => &[
                "R",
                self.first_mask,
                "Sender",
                "Hidden",
                "Account",
                "Orchid",
                "Status",
                "Z",
            ],
        };
        words
            .iter()
            .map(|&word| {
                if word.is_empty() {
                    Unit::ParaBreak
                } else {
                    form_units(word, "", "")[0]
                }
            })
            .collect()
    }
    pub fn visible(self) -> [Range<usize>; 4] {
        match self.layout {
            Layout::Full => [0..1, 2..5, 6..11, 12..16],
            Layout::Short => [0..1, 2..3, 5..9, 10..14],
            Layout::Minimum => [0..1, 2..3, 4..5, 6..8],
        }
    }
    pub fn output(self) -> DisclosedOutputPin {
        let release = match self.layout {
            Layout::Full => {
                "Record # Sender\nAccount # Amount Copper Contact Iris Region # Notes\nStatus Final"
            }
            Layout::Short => "Record # Sender # Amount Copper Contact Region # Notes\nStatus Final",
            Layout::Minimum => "R # Sender # Account # Status Z",
        };
        DisclosedOutputPin {
            digest: Sha256::digest(release.as_bytes()),
            page_count: 1,
            byte_size: release.len() as u64,
        }
    }
    pub fn steps(self) -> Vec<ObservedStep<'static>> {
        let units = self.units();
        let mut steps = vec![];
        for (i, r) in self.visible().into_iter().enumerate() {
            if i > 0 {
                steps.push(ObservedStep::Mask(MASKS[i - 1]))
            }
            steps.extend(units[r].iter().copied().map(ObservedStep::Visible));
        }
        steps
    }
    pub fn frame(self, proof: &[u8]) -> BoundedBuf {
        self.frame_for(proof, &self.units(), &self.visible(), &MASKS, self.output())
    }
    pub fn frame_for(
        self,
        proof: &[u8],
        units: &[Unit<'_>],
        visible: &[Range<usize>],
        masks: &[MaskId<'_>],
        output: DisclosedOutputPin,
    ) -> BoundedBuf {
        let f = &mut fuel();
        let mut coins = multi::FormCoins::multipage(&SEED, units.len(), f).unwrap();
        let tree = commit(
            units,
            Capacity::new(multi::CAPACITY_PAGES, f).unwrap(),
            &mut coins,
            f,
        )
        .unwrap();
        let handle = DocumentHandle::SignedBy {
            signer_key: Sha256::digest(self.key),
            signer_subject: SUBJECT.into(),
            policy: Policy {
                id: POLICY_ID.into(),
                digest: Sha256::digest(self.policy),
                canonicalizer: CANONICALIZER.into(),
            },
            relation_id: multi::RELATION_ID.into(),
            proof_system: ProofSystem::BinaryFieldSumcheckV1,
            witness: WitnessProofHandle {
                proof_id: "zkp_7f17e48224346a76e15353656f6b142f".into(),
                proof_digest: Sha256::digest(proof),
                proof_bytes: multi::PROOF_BYTES as u64,
            },
        };
        let path = open(
            &tree,
            &ApprovedPlan {
                visible,
                masks,
                handle: &handle,
                output,
            },
            f,
        )
        .unwrap();
        encode_frame(&path, f).unwrap()
    }
    pub fn path(self) -> VerifiedPath {
        check_path(
            &self.frame(&[]),
            &ObservedRelease {
                output: self.output(),
                steps: &self.steps(),
            },
            &mut fuel(),
        )
        .unwrap()
    }
    pub fn statement<'a>(self, path: &'a VerifiedPath, projection: &'a Digest32) -> Statement<'a> {
        Statement {
            path,
            public_projection: projection.as_bytes(),
            key_der: self.key,
            policy: self.policy,
            params: multi::parameters(),
        }
    }
}
