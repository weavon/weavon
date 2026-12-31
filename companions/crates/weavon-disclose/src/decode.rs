use crate::{
    Capacity, Commitment, Digest32 as D, DisclosedOutputPin, DocumentHandle, Error, Fuel, List,
    MaskId, NodeId, Policy, ProofSystem, PublicPath, Registration, Result, SignatureAlgorithm,
    Unit, WitnessProofHandle, copy_text, list, path::Step, product, require, unit::Opening,
};
use core::ops::RangeInclusive;
use weavon_base::json::{JsonKind as Kind, JsonRef as Node, JsonValue};

const FORBIDDEN: &[&str] = &[
    "original_digest",
    "original_digest_sha256",
    "original_pdf_digest",
    "original_signature",
    "pades_signature",
    "pades_signature_digest",
    "source_digest",
    "source_pdf_digest",
    "input_digest",
    "input_digest_sha256",
    "removed_count",
    "hidden_count",
    "redacted_count",
    "redacted_word_count",
    "removed_unit_count",
    "removed_text",
    "paragraph_count",
    "paragraph_index",
    "total_leaves",
    "unit_index",
    "source_position",
    "verdict",
    "passed",
    "valid",
    "status",
    "is_valid",
    "checked",
    "accepted",
    "verified",
    "checker_verdict",
];

fn screen(root: Node<'_>, f: &mut Fuel) -> Result<()> {
    let mut stack = List::new();
    stack.push(root, f)?;
    while let Some(node) = stack.pop() {
        f.step(1)?;
        match node.kind() {
            Kind::Object(n) => {
                for i in 0..n {
                    let (key, value) = node.field(i).ok_or(Error::Schema)?;
                    f.step(FORBIDDEN.len() + key.len())?;
                    if FORBIDDEN.contains(&key) {
                        return Err(Error::ForbiddenKey);
                    }
                    stack.push(value, f)?;
                }
            }
            Kind::Array(n) => {
                for i in 0..n {
                    stack.push(node.element(i).ok_or(Error::Schema)?, f)?;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

const MAX_NUMBER_CHARS: usize = 4300;
/// The powers of ten that the decimal type of the RFC 8 validator can hold.
const DECIMAL_SCALES: RangeInclusive<i64> = -1_999_999_999_999_999_997..=999_999_999_999_999_999;

fn integer(token: &str) -> Result<u64> {
    require(token.len() <= MAX_NUMBER_CHARS)?;
    let (mantissa, exp) = token.split_once(['e', 'E']).unwrap_or((token, "0"));
    let frac = mantissa.split_once('.').map_or(0, |(_, tail)| tail.len());
    let scale = exp
        .parse::<i64>()
        .map_err(|_| Error::Schema)?
        .checked_sub(frac as i64)
        .ok_or(Error::Schema)?;
    require(DECIMAL_SCALES.contains(&scale))?;
    let mut digits = mantissa
        .bytes()
        .filter(|&b| b != b'.' && b != b'-')
        .skip_while(|&b| b == b'0')
        .peekable();
    if digits.peek().is_none() {
        return Ok(0);
    }
    require(!mantissa.starts_with('-'))?;
    let mut zeros = 0i64;
    let mut value = 0u64;
    for b in digits {
        if b == b'0' {
            zeros += 1;
            continue;
        }
        if zeros > 19 {
            return Err(Error::Schema);
        }
        for _ in 0..=zeros {
            value = value.checked_mul(10).ok_or(Error::Schema)?;
        }
        value = value
            .checked_add(u64::from(b - b'0'))
            .ok_or(Error::Schema)?;
        zeros = 0;
    }
    let tail = scale.checked_add(zeros).ok_or(Error::Schema)?;
    require((0..=19).contains(&tail))?;
    value
        .checked_mul(10u64.pow(tail as u32))
        .ok_or(Error::Schema)
}

fn field<'a>(node: Node<'a>, name: &str) -> Result<Node<'a>> {
    node.get(name).ok_or(Error::Schema)
}
fn shape(node: Node<'_>, count: usize) -> Result<()> {
    require(node.kind() == Kind::Object(count))
}
fn array(node: Node<'_>) -> Result<usize> {
    match node.kind() {
        Kind::Array(n) => Ok(n),
        _ => Err(Error::Schema),
    }
}
fn element(node: Node<'_>, i: usize) -> Result<Node<'_>> {
    node.element(i).ok_or(Error::Schema)
}
fn string(node: Node<'_>) -> Result<&str> {
    match node.kind() {
        Kind::String(s) => Ok(s),
        _ => Err(Error::Schema),
    }
}
fn text<'a>(node: Node<'a>, name: &str) -> Result<&'a str> {
    string(field(node, name)?)
}
fn num(node: Node<'_>, name: &str) -> Result<u64> {
    match field(node, name)?.kind() {
        Kind::Number(s) => integer(s),
        _ => Err(Error::Schema),
    }
}
fn small(node: Node<'_>, name: &str) -> Result<u32> {
    num(node, name)?.try_into().map_err(|_| Error::Schema)
}
fn digest(node: Node<'_>, name: &str) -> Result<D> {
    D::from_hex(text(node, name)?).map_err(|_| Error::Schema)
}
fn id(node: Node<'_>, name: &str) -> Result<NodeId> {
    let s = text(node, name)?;
    require(s.len() == 32 && s.bytes().all(|b| matches!(b,b'0'..=b'9'|b'a'..=b'f')))?;
    Ok(u128::from_str_radix(s, 16)
        .map_err(|_| Error::Schema)?
        .to_be_bytes())
}

fn parse_handle(node: Node<'_>, f: &mut Fuel) -> Result<DocumentHandle> {
    let policy = Policy {
        id: copy_text(text(node, "policy_id")?, f)?,
        digest: digest(node, "policy_digest_sha256")?,
        canonicalizer: copy_text(text(node, "canonicalizer_id")?, f)?,
    };
    let handle = match text(node, "kind")? {
        "registered" => {
            shape(node, 9)?;
            let algorithm = match text(node, "signature_algorithm")? {
                "ecdsa_p384_sha384" => SignatureAlgorithm::EcdsaP384Sha384,
                "ed25519" => SignatureAlgorithm::Ed25519,
                "ml_dsa_65" => SignatureAlgorithm::MlDsa65,
                _ => return Err(Error::Schema),
            };
            DocumentHandle::Registered {
                registration: Registration {
                    document_handle: copy_text(text(node, "document_handle")?, f)?,
                    registry_id: copy_text(text(node, "registry_id")?, f)?,
                    issuer_key: digest(node, "issuer_key_fingerprint_sha256")?,
                    policy,
                    algorithm,
                },
                signature_b64: copy_text(text(node, "issuer_root_signature_b64")?, f)?,
            }
        }
        "signed_by" => {
            shape(node, 10)?;
            require(field(node, "zero_knowledge_masked")?.kind() == Kind::Bool(true))?;
            let proof_system = match text(node, "proof_system")? {
                "binary_field_sumcheck_v1" => ProofSystem::BinaryFieldSumcheckV1,
                "hash_masked_zk_v1" => ProofSystem::HashMaskedZkV1,
                _ => return Err(Error::Schema),
            };
            let proof = field(node, "witness_proof_handle")?;
            shape(proof, 3)?;
            DocumentHandle::SignedBy {
                signer_key: digest(node, "signer_key_fingerprint_sha256")?,
                signer_subject: copy_text(text(node, "signer_subject")?, f)?,
                policy,
                relation_id: copy_text(text(node, "relation_id")?, f)?,
                proof_system,
                witness: WitnessProofHandle {
                    proof_id: copy_text(text(proof, "proof_id")?, f)?,
                    proof_digest: digest(proof, "proof_digest_sha256")?,
                    proof_bytes: num(proof, "proof_bytes")?,
                },
            }
        }
        _ => return Err(Error::Schema),
    };
    handle.validate(f)?;
    Ok(handle)
}

fn opening(node: Node<'_>) -> Result<Opening> {
    Ok(Opening {
        slot: num(node, "tree_slot")?,
        from: id(node, "from_node")?,
        to: id(node, "to_node")?,
        salt: id(node, "salt")?,
    })
}

fn visible(node: Node<'_>) -> Result<Unit<'_>> {
    Ok(match text(node, "unit_kind")? {
        "word" => {
            let cell = node.get("table_cell_role").map(string).transpose()?;
            shape(node, 9 + usize::from(cell.is_some()))?;
            Unit::Word {
                text: text(node, "text")?,
                style: digest(node, "style_digest_sha256")?,
                outline: digest(node, "outline_digest_sha256")?,
                cell,
            }
        }
        "para_break" => {
            shape(node, 6)?;
            Unit::ParaBreak
        }
        "fixed_slot" => {
            shape(node, 11)?;
            Unit::Fixed {
                template: text(node, "template_id")?,
                slot: text(node, "slot_id")?,
                width: small(node, "slot_byte_length")?,
                value: text(node, "value_text")?,
                outline: digest(node, "outline_digest_sha256")?,
            }
        }
        _ => return Err(Error::Schema),
    })
}

fn step(node: Node<'_>, layers: u8, f: &mut Fuel) -> Result<Step> {
    match text(node, "step_kind")? {
        "visible_unit" => {
            let unit = visible(node)?;
            unit.validate(f)?;
            Ok(Step::Visible(opening(node)?, unit.owned(f)?))
        }
        "mask" => {
            shape(node, 5)?;
            let name = text(node, "mask_id")?;
            MaskId(name).validate()?;
            let items = field(node, "edges")?;
            let count = array(items)?;
            if count != usize::from(layers) {
                return Err(Error::Chain);
            }
            let mut edges = list(count, f)?;
            for i in 0..count {
                f.step(1)?;
                let edge = element(items, i)?;
                shape(edge, 5)?;
                if num(edge, "layer")? != i as u64 {
                    return Err(Error::Chain);
                }
                edges.push(opening(edge)?, f)?;
            }
            if edges[0].from != id(node, "from_node")?
                || edges[count - 1].to != id(node, "to_node")?
            {
                return Err(Error::Chain);
            }
            Ok(Step::Mask(copy_text(name, f)?, edges))
        }
        _ => Err(Error::Schema),
    }
}

fn check_class(node: Node<'_>, class: Capacity, handle: &DocumentHandle) -> Result<()> {
    shape(node, 5)?;
    let pages = text(node, "class_id")?
        .strip_prefix("radix3_")
        .and_then(|s| s.strip_prefix(handle.kind()))
        .and_then(|s| s.strip_prefix("_p"))
        .ok_or(Error::Schema)?;
    require(
        !pages.starts_with('0')
            && pages.bytes().all(|b| b.is_ascii_digit())
            && pages.parse::<u32>() == Ok(class.pages)
            && num(node, "tree_height")? == u64::from(class.height)
            && small(node, "padded_envelope_bytes")?
                == class.envelope(handle.detached_bytes() != 0)?
            && text(node, "leaf_byte_layout")? == "radix3_single_block_50b_v1"
            && text(node, "filler_domain_tag")? == "03",
    )
}

pub(crate) fn parse(bytes: &[u8], f: &mut Fuel) -> Result<PublicPath> {
    let doc = JsonValue::parse_bytes(bytes, f)?;
    let root = doc.root();
    screen(root, f)?;
    f.step(product(bytes.len(), 4)?)?;
    shape(root, 13)?;
    require(
        text(root, "schema")? == "weavon.disclosure" && text(root, "schema_version")? == "1.0",
    )?;
    let capacity = Capacity::new(small(root, "capacity_pages")?, f)?;
    require(
        num(root, "capacity_units")? == capacity.units
            && num(root, "layers")? == u64::from(capacity.layers),
    )?;
    let commitment = Commitment {
        root: digest(root, "merkle_root")?,
        capacity,
        start: id(root, "start_node")?,
        end: id(root, "end_node")?,
    };
    let handle = parse_handle(field(root, "handle")?, f)?;
    check_class(field(root, "proof_class")?, capacity, &handle)?;
    let file = field(root, "disclosed_output")?;
    shape(file, 3)?;
    let output = DisclosedOutputPin {
        digest: digest(file, "digest_sha256")?,
        page_count: small(file, "page_count")?,
        byte_size: num(file, "byte_size")?,
    };
    output.validate(capacity)?;
    let sequence = field(root, "steps")?;
    let count = array(sequence)?;
    if count == 0 || count as u64 > capacity.units {
        return Err(Error::Capacity);
    }
    let mut steps = list(count, f)?;
    for i in 0..count {
        f.step(1)?;
        steps.push(step(element(sequence, i)?, capacity.layers, f)?, f)?;
    }
    let proof = field(root, "merkle_proof")?;
    shape(proof, 3)?;
    require(
        text(proof, "hash_algorithm")? == "sha256"
            && num(proof, "tree_height")? == u64::from(capacity.height),
    )?;
    let nodes = field(proof, "siblings")?;
    let count = array(nodes)?;
    let mut siblings = list(count, f)?;
    for i in 0..count {
        f.step(64)?;
        siblings.push(
            D::from_hex(string(element(nodes, i)?)?).map_err(|_| Error::Schema)?,
            f,
        )?;
    }
    Ok(PublicPath {
        commitment,
        handle,
        output,
        steps,
        siblings,
    })
}
