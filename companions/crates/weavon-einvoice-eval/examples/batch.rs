#[path = "../tests/support/mod.rs"]
mod support;
use std::{hint::black_box, time::Instant};
use support::{fuel, sample};
use weavon_einvoice_eval::{
    Disposition, Edition, Profile, Result, Severity, StageOutcome, Syntax, validate,
};

fn main() -> Result<()> {
    let cases = [
        (Edition::Cen, Syntax::UblInvoice),
        (Edition::Cen, Syntax::CiiD16B),
        (Edition::XRechnung, Syntax::CiiD16B),
        (Edition::FacturX(Profile::En16931), Syntax::CiiD25A1),
    ];
    let samples: Vec<_> = (0..500)
        .map(|i| {
            let (ed, syntax) = cases[i % 4];
            let mut s = sample(ed, syntax, 12 + (i / 4) % 20);
            s.xml = s.xml.replace("AB-123", &format!("AB-{i:03}"));
            s
        })
        .collect();
    let jobs = samples
        .iter()
        .map(|s| s.job())
        .collect::<weavon_companion_ipc::Result<Vec<_>>>()?;
    let repeat = if std::env::args().any(|a| a == "--profile") {
        20
    } else {
        1
    };
    for _ in 0..repeat {
        let (mut steps, mut bytes, mut inputs, mut infos) = (0u64, 0u64, 0usize, 0usize);
        let start = Instant::now();
        for (s, j) in samples.iter().zip(&jobs) {
            let mut f = fuel();
            let r = validate(
                j.request,
                black_box(&j.body),
                j.meta,
                j.body.len() as u64,
                &mut f,
            )?;
            r.verify(j.request, s.xml.as_bytes(), &mut f)?;
            assert_eq!(r.disposition(), Disposition::Accepted);
            assert_eq!(r.outcomes, [StageOutcome::Passed; 2]);
            assert_eq!(r.findings.len(), 1);
            assert_eq!(r.findings[0].severity, Severity::Info);
            assert_eq!(r.findings[0].rule_id, "HAS-LINES");
            assert_eq!(f.depth(), 0);
            inputs += j.body.len();
            steps += (fuel().steps_left() - f.steps_left()) as u64;
            bytes += (fuel().bytes_left() - f.bytes_left()) as u64;
            infos += r.findings.len();
        }
        let elapsed = start.elapsed();
        assert_eq!(infos, 500);
        println!(
            "invoices={} errors=0 stages={} info={infos} body_bytes={inputs} steps={steps} fuel_bytes={bytes} elapsed_us={}",
            jobs.len(),
            jobs.len() * 2,
            elapsed.as_micros()
        );
    }
    Ok(())
}
