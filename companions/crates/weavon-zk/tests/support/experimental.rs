use super::*;

pub const NONCE: [u8; 32] = [0x55; 32];
pub struct Replay<'a> {
    pub case: Fixture,
    pub tape: &'a mut Tape,
}
impl weavon_disclose::ZkProofVerifier for Replay<'_> {
    fn verify(
        &mut self,
        path: &VerifiedPath,
        proof: &[u8],
        f: &mut Fuel,
    ) -> weavon_disclose::Result<()> {
        laboratory::verify_private(
            &self.case.tape_statement(path, &path.statement()),
            self.tape,
            &NONCE,
            proof,
            f,
        )
        .map_err(|_| weavon_disclose::Error::Witness)
    }
}

impl Fixture {
    pub fn tape_frame(self, proof: &[u8]) -> BoundedBuf {
        self.frame_with(
            proof,
            laboratory::PROOF_BYTES,
            [laboratory::RELATION_ID, laboratory::POLICY_ID],
            &mut TreeCoins::new(SEED),
        )
    }
    pub fn tape_path(self) -> VerifiedPath {
        checked(&self.tape_frame(&[]))
    }
    pub fn tape_statement<'a>(
        self,
        path: &'a VerifiedPath,
        projection: &'a Digest32,
    ) -> Statement<'a> {
        Statement {
            params: laboratory::parameters(),
            ..self.statement(path, projection)
        }
    }
    pub fn origin_frame(self, proof: &[u8]) -> BoundedBuf {
        let mut coins =
            origin::FormCoins::new(&SEED, "zkp_7f17e48224346a76e15353656f6b142f", &mut fuel())
                .unwrap();
        self.frame_with(
            proof,
            origin::PROOF_BYTES,
            [origin::RELATION_ID, POLICY_ID],
            &mut coins,
        )
    }
    pub fn origin_path(self) -> VerifiedPath {
        checked(&self.origin_frame(&[]))
    }
    pub fn origin_statement<'a>(
        self,
        path: &'a VerifiedPath,
        projection: &'a Digest32,
    ) -> Statement<'a> {
        Statement {
            params: origin::parameters(),
            ..self.statement(path, projection)
        }
    }
}
