use crate::{
    BoundedBuf, Commitment, Digest32 as D, DocumentHandle, Error, Fuel, PublicPath, Registration,
    Result, Unit, hash, path::Step, unit::Opening,
};

const HEX: &[u8; 16] = b"0123456789abcdef";

struct Writer<'a> {
    out: BoundedBuf,
    f: &'a mut Fuel,
}

impl<'a> Writer<'a> {
    fn new(f: &'a mut Fuel) -> Self {
        Self {
            out: BoundedBuf::new(),
            f,
        }
    }
    fn bytes(&mut self, s: &[u8]) -> Result<()> {
        self.f.step(s.len())?;
        self.out.extend_from_slice(s, self.f)?;
        Ok(())
    }
    fn sep(&mut self) -> Result<()> {
        if !matches!(self.out.last(), None | Some(b'{' | b'[' | b':')) {
            self.bytes(b",")?;
        }
        Ok(())
    }
    fn container(
        &mut self,
        pair: &[u8; 2],
        emit: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<()> {
        self.sep()?;
        self.bytes(&pair[..1])?;
        self.f.enter()?;
        let result = emit(self);
        self.f.leave()?;
        result?;
        self.bytes(&pair[1..])
    }
    fn key(&mut self, name: &'static str) -> Result<()> {
        self.sep()?;
        self.bytes(b"\"")?;
        self.bytes(name.as_bytes())?;
        self.bytes(b"\":")
    }
    fn text(&mut self, s: &str) -> Result<()> {
        self.sep()?;
        self.bytes(b"\"")?;
        self.f.step(s.len())?;
        let mut start = 0;
        for (i, b) in s.bytes().enumerate() {
            let escape: &[u8] = match b {
                b'"' => br#"\""#,
                b'\\' => br"\\",
                b'\n' => br"\n",
                b'\r' => br"\r",
                b'\t' => br"\t",
                8 => br"\b",
                12 => br"\f",
                0..=31 => &[
                    b'\\',
                    b'u',
                    b'0',
                    b'0',
                    HEX[(b >> 4) as usize],
                    HEX[(b & 15) as usize],
                ],
                _ => continue,
            };
            self.bytes(&s.as_bytes()[start..i])?;
            self.bytes(escape)?;
            start = i + 1;
        }
        self.bytes(&s.as_bytes()[start..])?;
        self.bytes(b"\"")
    }
    fn hex(&mut self, bytes: &[u8]) -> Result<()> {
        self.sep()?;
        let mut buf = [b'"'; 66];
        for (i, &b) in bytes.iter().enumerate() {
            buf[2 * i + 1] = HEX[(b >> 4) as usize];
            buf[2 * i + 2] = HEX[(b & 15) as usize];
        }
        self.bytes(&buf[..bytes.len() * 2 + 2])
    }
    fn number(&mut self, n: u64) -> Result<()> {
        self.sep()?;
        self.digits(n)
    }
    fn digits(&mut self, mut n: u64) -> Result<()> {
        let mut bytes = [0; 20];
        let mut i = 20;
        loop {
            i -= 1;
            bytes[i] = b'0' + (n % 10) as u8;
            n /= 10;
            if n == 0 {
                break;
            }
        }
        self.bytes(&bytes[i..])
    }
    fn string(&mut self, key: &'static str, s: &str) -> Result<()> {
        self.key(key)?;
        self.text(s)
    }
    fn integer(&mut self, key: &'static str, n: impl Into<u64>) -> Result<()> {
        self.key(key)?;
        self.number(n.into())
    }
    fn pin(&mut self, key: &'static str, b: &[u8]) -> Result<()> {
        self.key(key)?;
        self.hex(b)
    }

    fn handle(&mut self, handle: &DocumentHandle) -> Result<()> {
        self.container(b"{}", |w| {
            w.string("kind", handle.kind())?;
            match handle {
                DocumentHandle::Registered {
                    registration: r, ..
                } => {
                    w.string("document_handle", &r.document_handle)?;
                    w.string("registry_id", &r.registry_id)?;
                    w.pin("issuer_key_fingerprint_sha256", r.issuer_key.as_bytes())?;
                }
                DocumentHandle::SignedBy {
                    signer_key,
                    signer_subject,
                    ..
                } => {
                    w.pin("signer_key_fingerprint_sha256", signer_key.as_bytes())?;
                    w.string("signer_subject", signer_subject)?;
                }
            }
            let p = handle.policy();
            w.string("policy_id", &p.id)?;
            w.pin("policy_digest_sha256", p.digest.as_bytes())?;
            w.string("canonicalizer_id", &p.canonicalizer)?;
            match handle {
                DocumentHandle::Registered {
                    registration: r,
                    signature_b64,
                } => {
                    w.string("signature_algorithm", r.algorithm.name())?;
                    w.string("issuer_root_signature_b64", signature_b64)
                }
                DocumentHandle::SignedBy {
                    relation_id,
                    proof_system,
                    witness,
                    ..
                } => {
                    w.string("relation_id", relation_id)?;
                    w.string("proof_system", proof_system.name())?;
                    w.key("zero_knowledge_masked")?;
                    w.bytes(b"true")?;
                    w.key("witness_proof_handle")?;
                    w.container(b"{}", |w| {
                        w.string("proof_id", &witness.proof_id)?;
                        w.pin("proof_digest_sha256", witness.proof_digest.as_bytes())?;
                        w.integer("proof_bytes", witness.proof_bytes)
                    })
                }
            }
        })
    }
    fn opening(&mut self, op: &Opening) -> Result<()> {
        self.integer("tree_slot", op.slot)?;
        self.pin("from_node", &op.from)?;
        self.pin("to_node", &op.to)?;
        self.pin("salt", &op.salt)
    }
    fn visible(&mut self, op: &Opening, unit: Unit<'_>) -> Result<()> {
        self.string("step_kind", "visible_unit")?;
        self.string(
            "unit_kind",
            match unit {
                Unit::Word { .. } => "word",
                Unit::Fixed { .. } => "fixed_slot",
                Unit::ParaBreak => "para_break",
            },
        )?;
        self.opening(op)?;
        match unit {
            Unit::Word {
                text,
                style,
                outline,
                cell,
            } => {
                self.string("text", text)?;
                self.pin("style_digest_sha256", style.as_bytes())?;
                self.pin("outline_digest_sha256", outline.as_bytes())?;
                if let Some(role) = cell {
                    self.string("table_cell_role", role)?;
                }
            }
            Unit::Fixed {
                template,
                slot,
                width,
                value,
                outline,
            } => {
                self.string("template_id", template)?;
                self.string("slot_id", slot)?;
                self.integer("slot_byte_length", width)?;
                self.string("value_text", value)?;
                self.pin("outline_digest_sha256", outline.as_bytes())?;
            }
            Unit::ParaBreak => {}
        }
        Ok(())
    }
    fn steps(&mut self, steps: &[Step]) -> Result<()> {
        self.container(b"[]", |w| {
            for step in steps {
                w.container(b"{}", |w| match step {
                    Step::Visible(op, u) => w.visible(op, u.borrowed()),
                    Step::Mask(id, edges) => {
                        w.string("step_kind", "mask")?;
                        w.string("mask_id", id)?;
                        w.pin("from_node", &edges.first().ok_or(Error::Chain)?.from)?;
                        w.pin("to_node", &edges.last().ok_or(Error::Chain)?.to)?;
                        w.key("edges")?;
                        w.container(b"[]", |w| {
                            for (i, op) in edges.iter().enumerate() {
                                w.container(b"{}", |w| {
                                    w.integer("layer", i as u64)?;
                                    w.opening(op)
                                })?;
                            }
                            Ok(())
                        })
                    }
                })?;
            }
            Ok(())
        })
    }
}

pub fn registration_payload(
    commitment: Commitment,
    r: &Registration,
    f: &mut Fuel,
) -> Result<BoundedBuf> {
    if commitment.start == commitment.end {
        return Err(Error::Chain);
    }
    r.validate(f)?;
    let mut w = Writer::new(f);
    w.container(b"[]", |w| {
        w.text(&r.document_handle)?;
        w.text(&r.registry_id)?;
        w.hex(commitment.root.as_bytes())?;
        w.text(&r.policy.id)?;
        w.hex(r.policy.digest.as_bytes())?;
        w.text(&r.policy.canonicalizer)?;
        w.number(commitment.capacity.pages.into())?;
        w.hex(&commitment.start)?;
        w.hex(&commitment.end)
    })?;
    Ok(w.out)
}

impl PublicPath {
    /// The digest that the approver compares before a release.
    ///
    /// It binds the tier, the issuer or signer identity, the policy, the commitment,
    /// the disclosed output and the steps. It leaves out the issuer signature and
    /// [`WitnessProofHandle`](crate::WitnessProofHandle), because both can follow
    /// approval. A proof can bind this digest without a cycle through its own digest.
    pub fn statement(&self, f: &mut Fuel) -> Result<D> {
        let mut w = Writer::new(f);
        w.steps(&self.steps)?;
        let steps = hash(&[&w.out], w.f)?;
        let mut w = Writer::new(f);
        let c = self.commitment;
        let p = self.handle.policy();
        w.container(b"[]", |w| {
            w.text(self.handle.kind())?;
            match &self.handle {
                DocumentHandle::Registered {
                    registration: r, ..
                } => {
                    w.text(&r.document_handle)?;
                    w.text(&r.registry_id)?;
                    w.hex(r.issuer_key.as_bytes())?;
                    w.text(r.algorithm.name())?;
                }
                DocumentHandle::SignedBy {
                    signer_key,
                    signer_subject,
                    relation_id,
                    proof_system,
                    ..
                } => {
                    w.hex(signer_key.as_bytes())?;
                    w.text(signer_subject)?;
                    w.text(relation_id)?;
                    w.text(proof_system.name())?;
                }
            }
            w.hex(c.root.as_bytes())?;
            w.text(&p.id)?;
            w.hex(p.digest.as_bytes())?;
            w.text(&p.canonicalizer)?;
            w.number(c.capacity.pages.into())?;
            w.hex(&c.start)?;
            w.hex(&c.end)?;
            w.hex(self.output.digest.as_bytes())?;
            w.number(self.output.page_count.into())?;
            w.number(self.output.byte_size)?;
            w.hex(steps.as_bytes())
        })?;
        hash(&[&w.out], w.f)
    }
}

/// The exact bytes that a certificate pins as `registration.json`.
///
/// They are the compact RFC 8 `handle` object, with the issuer signature. Only a
/// [`DocumentHandle::Registered`] has them.
pub fn registration_artifact(handle: &DocumentHandle, f: &mut Fuel) -> Result<BoundedBuf> {
    if !matches!(handle, DocumentHandle::Registered { .. }) {
        return Err(Error::Authorization);
    }
    handle.validate(f)?;
    let mut w = Writer::new(f);
    w.handle(handle)?;
    Ok(w.out)
}

pub(crate) fn payload(path: &PublicPath, f: &mut Fuel) -> Result<BoundedBuf> {
    let mut w = Writer::new(f);
    let c = path.commitment;
    let class = c.capacity;
    w.container(b"{}", |w| {
        w.string("schema", "weavon.disclosure")?;
        w.string("schema_version", "1.0")?;
        w.pin("merkle_root", c.root.as_bytes())?;
        w.integer("capacity_pages", class.pages)?;
        w.integer("capacity_units", class.units)?;
        w.integer("layers", class.layers)?;
        w.pin("start_node", &c.start)?;
        w.pin("end_node", &c.end)?;
        w.key("proof_class")?;
        w.container(b"{}", |w| {
            w.key("class_id")?;
            w.bytes(b"\"radix3_")?;
            w.bytes(path.handle.kind().as_bytes())?;
            w.bytes(b"_p")?;
            w.digits(class.pages.into())?;
            w.bytes(b"\"")?;
            w.integer("tree_height", class.height)?;
            w.integer("padded_envelope_bytes", path.envelope()?)?;
            w.string("leaf_byte_layout", "radix3_single_block_50b_v1")?;
            w.string("filler_domain_tag", "03")
        })?;
        w.key("handle")?;
        w.handle(&path.handle)?;
        w.key("disclosed_output")?;
        w.container(b"{}", |w| {
            w.pin("digest_sha256", path.output.digest.as_bytes())?;
            w.integer("page_count", path.output.page_count)?;
            w.integer("byte_size", path.output.byte_size)
        })?;
        w.key("steps")?;
        w.steps(&path.steps)?;
        w.key("merkle_proof")?;
        w.container(b"{}", |w| {
            w.string("hash_algorithm", "sha256")?;
            w.integer("tree_height", class.height)?;
            w.key("siblings")?;
            w.container(b"[]", |w| {
                for d in path.siblings.iter() {
                    w.hex(d.as_bytes())?;
                }
                Ok(())
            })
        })
    })?;
    Ok(w.out)
}

pub(crate) fn inventory(words: &[D], f: &mut Fuel) -> Result<BoundedBuf> {
    let mut w = Writer::new(f);
    w.container(b"[]", |w| {
        for (i, word) in words.iter().enumerate() {
            let key = hash(
                &[
                    b"weavon.public_word.v1\0",
                    &(i as u64).to_be_bytes(),
                    word.as_bytes(),
                ],
                w.f,
            )?;
            w.hex(key.as_bytes())?;
        }
        Ok(())
    })?;
    Ok(w.out)
}
