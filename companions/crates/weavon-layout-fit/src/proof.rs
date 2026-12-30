use super::*;
use alloc::rc::Rc;
use flow::{
    CertificatePinRole, GroundedCertificate, LayoutDocument, OptimumCandidate, WireRational,
};
use search::Solution;
use weavon_proof_check::{
    self as checker,
    cost::{LayoutPin, verify_layout},
    wire::{CheckerResult, replay_certificate},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fit {
    Feasible {
        frame: Frame,
        choices: Vec<Choice>,
        join: Digest32,
        rfc13_json: String,
        optimum_cert_json: String,
    },
    TooFull {
        frame: Frame,
        witness: TooFullWitness,
        domain_table: Digest32,
        rfc13_json: String,
        too_full_cert_json: String,
        realized_optimum_cert_json: String,
    },
}
impl Fit {
    pub fn frame(&self) -> &Frame {
        match self {
            Self::Feasible { frame, .. } | Self::TooFull { frame, .. } => frame,
        }
    }
    pub fn layout(&self) -> &str {
        match self {
            Self::Feasible { rfc13_json, .. } | Self::TooFull { rfc13_json, .. } => rfc13_json,
        }
    }
    /// Serialize the measured cold layout with the host's elapsed milliseconds.
    pub fn emit_layout(&self, elapsed_ms: f64, f: &mut Fuel) -> Result<String> {
        let mut doc = portable(f, self.layout().len().saturating_mul(32), |f| {
            Ok(LayoutDocument::from_json_verified(self.layout(), f)?)
        })?;
        doc.timing.elapsed_ms = elapsed_ms;
        Ok(doc.to_json(f)?)
    }
    pub fn optimum(&self) -> &str {
        match self {
            Self::Feasible {
                optimum_cert_json, ..
            } => optimum_cert_json,
            Self::TooFull {
                realized_optimum_cert_json,
                ..
            } => realized_optimum_cert_json,
        }
    }
    pub fn infeasibility(&self) -> Option<&str> {
        match self {
            Self::TooFull {
                too_full_cert_json, ..
            } => Some(too_full_cert_json),
            _ => None,
        }
    }
}
impl Frame {
    pub fn domain_bytes(&self, f: &mut Fuel) -> Result<Vec<u8>> {
        encode::table(&self.inventory, &self.rows, f)
    }
}
pub fn fit(
    input: &ValidatedFit,
    domain: &Domain,
    shaper: &mut dyn Shaper,
    labels: &mut dyn LabelMeasurer,
    f: &mut Fuel,
) -> Result<Fit> {
    solve(measure_domain(input, domain, shaper, labels, f)?, f)
}
pub fn solve(inventory: Inventory, f: &mut Fuel) -> Result<Fit> {
    let before = f.steps_left();
    let (rows, mut stats) = inventory.search(f)?;
    let table_digest = Sha256::digest(&encode::table(&inventory, &rows, f)?);
    let solution = inventory.resolve(&rows, table_digest, f)?;
    let pages = inventory.paint(&solution.selected, f)?;
    let bytes = encode::frame(
        table_digest,
        &inventory.design,
        &solution.selected,
        &pages,
        f,
    )?;
    let proofs = publish(&inventory, &solution, &pages, &bytes, table_digest, f)?;
    stats.fuel_steps += before - f.steps_left();
    let frame = Frame {
        design: inventory.design.clone(),
        pages,
        selected: solution.selected,
        frontier: solution.frontier,
        rows,
        bytes,
        stats,
        inventory: Rc::new(inventory),
    };
    let rfc13_json = proofs.layout.to_json(f)?;
    let optimum_cert_json = proofs.optimum.certificate_json;
    match (solution.witness, proofs.full) {
        (Some(witness), Some(proof)) => Ok(Fit::TooFull {
            frame,
            witness,
            domain_table: table_digest,
            rfc13_json,
            too_full_cert_json: proof.certificate_json,
            realized_optimum_cert_json: optimum_cert_json,
        }),
        (None, None) => Ok(Fit::Feasible {
            choices: frame.selected.choices.clone(),
            frame,
            join: proofs.optimum.table_digest_sha256,
            rfc13_json,
            optimum_cert_json,
        }),
        _ => Err(Error::Mismatch),
    }
}

struct Proofs {
    layout: LayoutDocument,
    optimum: GroundedCertificate,
    full: Option<GroundedCertificate>,
}
fn candidate(inv: &Inventory, p: &Point) -> Result<OptimumCandidate> {
    let cost = |x| {
        i128::try_from(x)
            .map(WireRational::from_int)
            .map_err(|_| Error::Arithmetic)
    };
    let t = &inv.trials[p.tuple];
    let breaks = p
        .breaks
        .iter()
        .enumerate()
        .map(|(i, &b)| {
            let offset = if inv.input.policy.allow_blanks || !inv.design.anchors.is_empty() {
                i + 1
            } else {
                0
            };
            (b as u64)
                .checked_add(offset as u64)
                .ok_or(Error::Arithmetic)
        })
        .collect::<Result<_>>()?;
    Ok(OptimumCandidate {
        state_in: format!("in.{}", p.tuple),
        state_out: format!("out.{}", p.tuple),
        prefix_cost: cost(t.wording)?,
        span_cost: cost(t.layout)?,
        suffix_cost: cost(t.micro)?,
        total_cost: cost(p.total_cost)?,
        breaks,
    })
}
fn publish(
    inv: &Inventory,
    s: &Solution,
    pages: &[Page],
    bytes: &[u8],
    digest: Digest32,
    f: &mut Fuel,
) -> Result<Proofs> {
    let i = &inv.input;
    let policy_id = format!("fit.v1_{digest}");
    let frame_hash = format!("{}", Sha256::digest(bytes));
    let revision = &i.revision;
    let generation = i.generation;
    let page_count = pages.len() as u64;
    let target = i.target as u64;
    let chosen = candidate(inv, &s.selected)?;
    let suffix_cut = *chosen.breaks.last().ok_or(Error::Mismatch)?;
    let optimum = flow::build_optimum_certificate(
        &flow::OptimumCertificateInput {
            cert_id: &format!("cert_{}", &frame_hash[..32]),
            policy_id: &policy_id,
            policy_version: "1.0.0",
            revision_id: revision,
            generation,
            source_bytes: &i.source,
            frame_bytes: bytes,
            page_count,
            prefix_cut: 0,
            suffix_cut,
            chosen,
            candidates: s
                .candidates
                .iter()
                .map(|p| candidate(inv, p))
                .collect::<Result<_>>()?,
            least_outside_window: None,
        },
        f,
    )?;
    let (full, outcome) = if let Some(w) = &s.witness {
        let required_reduction_sp = w.required_reduction_sp;
        let proof = flow::build_toofull_certificate(
            &flow::TooFullCertificateInput {
                cert_id: &format!("cert_{}", &frame_hash[32..]),
                policy_id: &policy_id,
                policy_version: "1.0.0",
                revision_id: revision,
                generation,
                source_bytes: &i.source,
                frame_bytes: bytes,
                target_page_count: target,
                available_budget_sp: w.available_budget,
                required_reduction_sp,
                domain_cases: &w.cases,
            },
            f,
        )?;
        let outcome = flow::WireFitOutcome::TooFull {
            minimum_achievable_pages: page_count,
            required_reduction_sp,
            infeasibility_certificate_digest_sha256: proof.certificate_digest_sha256,
        };
        (Some(proof), outcome)
    } else {
        (
            None,
            flow::WireFitOutcome::Feasible {
                achieved_pages: page_count,
                overflow_boxes: 0,
                cost_certificate_digest_sha256: Some(optimum.certificate_digest_sha256),
            },
        )
    };
    let mut frames = Vec::new();
    for p in pages {
        let page = p.number as u64;
        frames.push(flow::WirePageFrame {
            page,
            width_sp: inv.design.spread.page_width.0,
            height_sp: inv.design.spread.page_height.0,
            line_count: p.placements.iter().map(|p| p.unit.lines()).sum(),
            overflow_boxes: 0,
            boundary_in: flow::BoundaryState::flushed(page),
            boundary_out: flow::BoundaryState::flushed(page + 1),
        });
    }
    let wording_candidates = i
        .candidates
        .iter()
        .zip(&inv.deltas)
        .map(|(c, &width_delta_sp)| flow::WireWordingCandidate {
            slot_id: c.choice.slot.0.clone(),
            candidate_id: c.choice.candidate.0.clone(),
            chosen: s.selected.choices.contains(&c.choice),
            width_delta_sp,
            source_authority: flow::SourceAuthority::CallerSupplied,
            text_digest_sha256: Some(Sha256::digest(c.text.as_bytes())),
        })
        .collect();
    let bounds = |a: Axis, factor: i128, low: i128, high: i128| {
        let d = i128::from(a.denominator);
        let endpoint = |value: i64| {
            let n = i128::from(value) * factor;
            if n * 100 == low * d {
                low as f64 / 100.
            } else if n * 100 == high * d {
                high as f64 / 100.
            } else {
                (n as f64 / d as f64).clamp(low as f64 / 100., high as f64 / 100.)
            }
        };
        (endpoint(a.first), endpoint(a.last))
    };
    let (hz_scale_min_pct, hz_scale_max_pct) = bounds(inv.domain.hz_scale, 100, 9500, 10500);
    let (tracking_min_em, tracking_max_em) = bounds(inv.domain.tracking, 1, -5, 5);
    let (leading_min_pct, leading_max_pct) = bounds(inv.domain.leading, 100, 8500, 12000);
    let doc = LayoutDocument {
        layout_id: format!("lay_{}", &frame_hash[..32]),
        producer: "weavon-layout-fit".into(),
        engine_version: "0.4.0".into(),
        policy_id: Some(policy_id),
        profile: flow::LayoutProfile::MultilingualFit,
        chooser_kind: flow::ChooserKind::Optimize,
        freshness: flow::Freshness::Exact,
        revision_id: revision.clone(),
        generation,
        source_digest_sha256: optimum.source_digest_sha256,
        frame_digest_sha256: optimum.frame_digest_sha256,
        timing: flow::TimingTelemetry {
            edit_class: flow::EditClass::ColdFull,
            elapsed_ms: 0.,
            deadline_ms: None,
        },
        page_count,
        pages: frames,
        book_state: None,
        word_replay_config: None,
        fit_contract: Some(flow::WireMultilingualFitContract {
            target_page_count: target,
            script_direction: i.language.direction(),
            mirror_spreads: i.policy.mirror_spreads,
            cjk_kinsoku_mode: i.policy.kinsoku,
            micro_typography_bounds: flow::WireMicroTypographyBounds {
                hz_scale_min_pct,
                hz_scale_max_pct,
                tracking_min_em,
                tracking_max_em,
                leading_min_pct,
                leading_max_pct,
            },
            wording_candidates,
            fit_outcome: outcome,
        }),
        optimum_certificate_digest_sha256: Some(optimum.certificate_digest_sha256),
    };
    Ok(Proofs {
        layout: doc,
        optimum,
        full,
    })
}

struct Host<'a> {
    artifacts: &'a GroundedCertificate,
    revision: &'a str,
    request: Digest32,
}
impl checker::Pins for Host<'_> {
    fn load(
        &mut self,
        role: &str,
        id: &str,
        digest: Digest32,
        f: &mut Fuel,
    ) -> checker::R<checker::Buf> {
        let g = self.artifacts;
        let bytes = match role {
            "source_document" if id == g.source_artifact_id => &g.source_bytes,
            "source_tree" if id == self.revision => &g.source_bytes,
            "policy" if id == g.policy_id => &g.policy_bytes,
            "layout_frame" if id == g.frame_artifact_id => &g.frame_bytes,
            "population" if id == g.population_source => &g.population_bytes,
            _ => return Err(checker::Error::Evidence),
        };
        if Sha256::digest(bytes) != digest {
            return Err(checker::Error::Mismatch);
        }
        let mut out = checker::Buf::new();
        out.extend_from_slice(bytes, f)?;
        Ok(out)
    }
    fn observe(
        &mut self,
        profile: &str,
        digest: Digest32,
        f: &mut Fuel,
    ) -> checker::R<checker::Buf> {
        if profile != "replay.cost_table" || digest != self.request {
            return Err(checker::Error::Evidence);
        }
        let mut out = checker::Buf::new();
        out.extend_from_slice(&self.artifacts.table_bytes, f)?;
        Ok(out)
    }
}
fn check(
    doc: &LayoutDocument,
    layout: &str,
    raw: &str,
    g: &GroundedCertificate,
    pin: LayoutPin,
    f: &mut Fuel,
) -> Result<()> {
    let role = match pin {
        LayoutPin::Optimum => CertificatePinRole::Optimum,
        LayoutPin::Infeasibility => CertificatePinRole::Infeasibility,
    };
    doc.verify_paired_certificate(raw.as_bytes(), role, f)?;
    if replay_certificate(raw.as_bytes(), f)? != CheckerResult::Verified {
        return Err(Error::Mismatch);
    }
    let request = Sha256::digest(&checker::coverage::request(
        g.certificate_json.as_bytes(),
        f,
    )?);
    let mut host = Host {
        artifacts: g,
        revision: &doc.revision_id,
        request,
    };
    verify_layout(layout.as_bytes(), raw.as_bytes(), pin, &mut host, f)?;
    if raw != g.certificate_json {
        return Err(Error::Mismatch);
    }
    Ok(())
}
pub fn verify(input: &ValidatedFit, domain: &Domain, result: &Fit, f: &mut Fuel) -> Result<()> {
    input.validate(domain, f)?;
    let inv = &result.frame().inventory;
    if input != &inv.input || domain != &inv.domain {
        return Err(Error::Mismatch);
    }
    verify_against(inv, result, f)
}
pub fn verify_against(inv: &Inventory, result: &Fit, f: &mut Fuel) -> Result<()> {
    let frame = result.frame();
    inv.replay(&frame.rows, f)?;
    let digest = Sha256::digest(&encode::table(inv, &frame.rows, f)?);
    let solution = inv.resolve(&frame.rows, digest, f)?;
    if solution.selected != frame.selected
        || solution.frontier != frame.frontier
        || inv.design != frame.design
    {
        return Err(Error::Mismatch);
    }
    let pages = inv.paint(&solution.selected, f)?;
    if pages != frame.pages
        || encode::frame(digest, &inv.design, &solution.selected, &pages, f)? != frame.bytes
    {
        return Err(Error::Mismatch);
    }
    let proofs = publish(inv, &solution, &pages, &frame.bytes, digest, f)?;
    verify_wires(
        result.layout(),
        result.optimum(),
        result.infeasibility(),
        &proofs,
        f,
    )?;
    match (result, solution.witness) {
        (Fit::Feasible { choices, join, .. }, None)
            if *choices == solution.selected.choices
                && *join == proofs.optimum.table_digest_sha256 =>
        {
            Ok(())
        }
        (
            Fit::TooFull {
                witness,
                domain_table,
                ..
            },
            Some(w),
        ) if *witness == w && *domain_table == digest => Ok(()),
        _ => Err(Error::Mismatch),
    }
}

fn verify_wires(
    layout: &str,
    optimum: &str,
    infeasible: Option<&str>,
    proofs: &Proofs,
    f: &mut Fuel,
) -> Result<()> {
    let mut bytes = layout.len().saturating_mul(64);
    for proof in core::iter::once(&proofs.optimum).chain(proofs.full.iter()) {
        bytes = bytes
            .saturating_add(proof.certificate_json.len().saturating_mul(48))
            .saturating_add(proof.table_bytes.len().saturating_mul(24))
            .saturating_add(proof.source_bytes.len())
            .saturating_add(proof.frame_bytes.len());
    }
    portable(f, bytes, |f| {
        let doc = LayoutDocument::from_json_verified(layout, f)?;
        check(
            &doc,
            layout,
            optimum,
            &proofs.optimum,
            LayoutPin::Optimum,
            f,
        )?;
        match (&proofs.full, infeasible) {
            (Some(full), Some(raw)) => check(&doc, layout, raw, full, LayoutPin::Infeasibility, f)?,
            (None, None) => {}
            _ => return Err(Error::Mismatch),
        }
        let mut expected = proofs.layout.clone();
        expected.timing.elapsed_ms = doc.timing.elapsed_ms;
        if layout != expected.to_json(f)? {
            return Err(Error::Mismatch);
        }
        Ok(())
    })
}

#[derive(Clone, Copy)]
pub struct Detached<'a> {
    pub source: &'a [u8],
    pub frame: &'a [u8],
    pub table: &'a [u8],
    pub layout: &'a str,
    pub optimum: &'a str,
    pub infeasibility: Option<&'a str>,
}
pub fn replay_detached(inv: &Inventory, files: Detached<'_>, f: &mut Fuel) -> Result<()> {
    if files.source != inv.input.source {
        return Err(Error::Mismatch);
    }
    let rows = encode::read_table(inv, files.table, f)?;
    inv.replay(&rows, f)?;
    let digest = Sha256::digest(files.table);
    let solution = inv.resolve(&rows, digest, f)?;
    let pages = inv.paint(&solution.selected, f)?;
    if encode::frame(digest, &inv.design, &solution.selected, &pages, f)? != files.frame {
        return Err(Error::Mismatch);
    }
    let proofs = publish(inv, &solution, &pages, files.frame, digest, f)?;
    verify_wires(files.layout, files.optimum, files.infeasibility, &proofs, f)
}
