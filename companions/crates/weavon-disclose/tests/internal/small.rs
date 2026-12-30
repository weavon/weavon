use crate::*;
use alloc::vec::Vec;

struct Counter(u64);

impl Entropy for Counter {
    fn fill(&mut self, out: &mut [u8], f: &mut Fuel) -> Result<()> {
        f.step(1)?;
        self.0 += 1;
        out[..8].copy_from_slice(&self.0.to_be_bytes());
        Ok(())
    }
}

#[test]
fn every_interval_in_small_graphs() {
    let f = &mut Fuel::new(200_000_000, 400_000_000, 10);
    let d = Digest32::from_bytes([1; 32]);
    let handle = DocumentHandle::Registered {
        registration: Registration {
            document_handle: "doc_test".into(),
            registry_id: "a.b".into(),
            issuer_key: d,
            policy: Policy {
                id: "p.x".into(),
                digest: d,
                canonicalizer: "c.d".into(),
            },
            algorithm: SignatureAlgorithm::Ed25519,
        },
        signature_b64: "YWJj".into(),
    };
    let output = DisclosedOutputPin {
        digest: d,
        page_count: 1,
        byte_size: 1,
    };
    let all = [Unit::ParaBreak; 29];
    for n in [1, 2, 3, 4, 8, 9, 10, 27, 28, 29] {
        let class = Capacity::small(n as u32, f).unwrap();
        let tree = commit(&all[..n], class, &mut Counter(17), f).unwrap();
        let pinned = match n {
            1 => Some("83cac7fb59dc03969c82b32152671db6e7369af7f9e3842a513d1fa293d91fdc"),
            9 => Some("1a8d7a3e0eebdda02f18d0654545881fa6698055537d47a74e9deb75a05fcdbb"),
            29 => Some("06708167b3207dce2cf7349517b41e77451c5215ab4963307e1ebf39edc4256b"),
            _ => None,
        };
        if let Some(root) = pinned {
            assert_eq!(tree.commitment().root, Digest32::from_hex(root).unwrap());
        }
        for a in 0..n {
            for b in a + 1..=n {
                let ranges: Vec<_> = [0..a, b..n].into_iter().filter(|r| !r.is_empty()).collect();
                let public = open(
                    &tree,
                    &ApprovedPlan {
                        visible: &ranges,
                        masks: &[MaskId("m_7")],
                        handle: &handle,
                        output,
                    },
                    f,
                )
                .unwrap();
                let mut steps = alloc::vec![ObservedStep::Visible(Unit::ParaBreak);n-(b-a)];
                steps.insert(a, ObservedStep::Mask(MaskId("m_7")));
                let file = ObservedRelease {
                    steps: &steps,
                    output,
                };
                let v = check_decoded(
                    Decoded {
                        public,
                        artifact: b"test",
                    },
                    &file,
                    f,
                )
                .unwrap();
                assert_eq!(v.commitment(), tree.commitment());
            }
        }
    }
}
