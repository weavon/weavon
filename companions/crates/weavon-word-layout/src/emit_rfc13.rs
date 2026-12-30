use super::*;
use alloc::{format, string::ToString};
use weavon_flow::{
    ChooserKind, EditClass, Freshness, LayoutDocument, LayoutProfile, TimingTelemetry,
    WirePageFrame, WireWordReplayConfig, canonical_page_frames_bytes,
};
pub(crate) fn encode(
    replay: &WordReplayOutput,
    profile: &WordReplayProfile,
    (source, atoms): (Digest32, Digest32),
    complete: bool,
    f: &mut Fuel,
) -> Result<BoundedBuf> {
    let policy = &profile.chooser().policy;
    let mut pages = BoundedVec::new();
    for p in &replay.pages {
        f.step(1)?;
        pages.push(
            WirePageFrame {
                page: p.page,
                width_sp: p.width_sp.0,
                height_sp: p.height_sp.0,
                line_count: p.line_count,
                overflow_boxes: p.overflow_boxes,
                boundary_in: p.boundary_in,
                boundary_out: p.boundary_out,
            },
            f,
        )?;
    }
    let frames = canonical_page_frames_bytes(&pages, f)?;
    f.step(frames.len())?;
    let frame = Sha256::digest(&frames);
    f.reserve(4096)?;
    let replay_config = WireWordReplayConfig {
        compat_version: policy.compat_version,
        compat_flags: policy.compat_flags.clone(),
        font_metrics_digest_sha256: policy.font_metrics_digest_sha256,
        anchor_resolution_policy: "word_single_pass_replay".to_string(),
        anchored_drawing_count: Some(replay.anchors.len() as u64),
    };
    let mut id = Sha256::new();
    for d in [source, atoms, frame, policy.font_metrics_digest_sha256] {
        id.update(d.as_bytes());
    }
    id.update(policy.compat_version.as_str().as_bytes());
    let document = LayoutDocument {
        layout_id: format!("lay_{}", &format!("{:x}", id.finalize())[..32]),
        producer: "weavon-word-layout".into(),
        engine_version: env!("CARGO_PKG_VERSION").into(),
        policy_id: Some(format!(
            "word.compat_replay_{}_v1",
            policy.compat_version.as_str().trim_start_matches("word_")
        )),
        profile: LayoutProfile::WordReplay,
        chooser_kind: ChooserKind::Replay,
        freshness: if complete {
            Freshness::Exact
        } else {
            Freshness::Pending
        },
        revision_id: format!("docx-{source:x}"),
        generation: 0,
        source_digest_sha256: source,
        frame_digest_sha256: frame,
        timing: TimingTelemetry {
            edit_class: EditClass::ColdFull,
            elapsed_ms: 0.,
            deadline_ms: None,
        },
        page_count: pages.len() as u64,
        pages: pages.into_vec(),
        book_state: None,
        word_replay_config: Some(replay_config),
        fit_contract: None,
        optimum_certificate_digest_sha256: None,
    };
    let json = document.to_json(f)?;
    let parsed = LayoutDocument::from_json_verified(&json, f)?;
    if parsed != document {
        return Err(WordLayoutError::Invalid("layout round trip"));
    }
    let mut out = BoundedBuf::new();
    out.extend_from_slice(json.as_bytes(), f)?;
    Ok(out)
}
