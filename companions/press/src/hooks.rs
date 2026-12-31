use crate::wire::{Error::*, *};
use weavon_base::{
    Fuel,
    hash::Sha256,
    json::{JsonKind, JsonRef as J},
};

fn amendment(v: J<'_>, n: u32, source: &str, id: &str) -> Result<weavon_current_engine::Amendment> {
    use weavon_current_engine::*;
    let clause = string(v, "clause")?;
    let op = Operation::ReplaceQuotedSpan {
        within: Reference::parse(string(v, "section")?).map_err(|_| Invalid)?,
        extent: Extent::Whole,
        find: string(v, "find")?.into(),
        replace: string(v, "replace")?.into(),
        occurrences: Occurrences::One,
    };
    Ok(Amendment {
        document: Document::new(SourceId::new(source).map_err(|_| Invalid)?, clause.into()),
        number: Some(AmendmentNumber::new(n).ok_or(Invalid)?),
        effective: Effective::On(Date::new(string(v, "effective")?).map_err(|_| Invalid)?),
        cites: Vec::new(),
        instructions: vec![Instruction::new(id, clause, op)],
    })
}

pub(crate) fn current(v: J<'_>) -> Result<String> {
    use weavon_current_engine::*;
    let amendments = if let Some(rows) = v.get("amendments") {
        shape(v, 3)?;
        let rows = items(rows)?;
        check((1..=32).contains(&rows.len()))?;
        let mut amendments = Vec::with_capacity(rows.len());
        for row in rows {
            shape(row, 6)?;
            let n = number(row, "number")?.try_into().map_err(|_| Invalid)?;
            amendments.push(amendment(
                row,
                n,
                &format!("amendment-{n}.txt"),
                &format!("edit-{n}"),
            )?);
        }
        amendments
    } else {
        shape(v, 7)?;
        vec![amendment(v, 1, "amendment.txt", "edit")?]
    };
    let base = Baseline {
        document: Document::new(
            SourceId::new("base.txt").map_err(|_| Invalid)?,
            string(v, "text")?.into(),
        ),
        text_date: None,
        applied_through: None,
    };
    let result = consolidate(
        &base,
        &amendments,
        Date::new(string(v, "as_of")?).map_err(|_| Invalid)?,
    );
    let edits = result
        .resolutions()
        .iter()
        .map(Resolution::to_json)
        .collect::<Vec<_>>()
        .join(",");
    let text = match result {
        Consolidation::Complete { document, .. } => quote(document.text()),
        Consolidation::Blocked(_) => "null".into(),
    };
    Ok(format!(r#"{{"text":{text},"resolutions":[{edits}]}}"#))
}

pub(crate) fn chart(j: Job<'_, '_>, f: &mut Fuel) -> Result<Vec<u8>> {
    use weavon_unplot::*;
    enum Selection {
        Panel(u32),
        Dimensions(f64, f64),
    }
    let selection = if j.host_mode {
        shape(j.meta, 1)?;
        Selection::Panel(number(j.meta, "panel")?.try_into().map_err(|_| Invalid)?)
    } else {
        shape(j.meta, 3)?;
        let side = |name| match field(j.meta, name)?.kind() {
            JsonKind::Number(n) => finite(n).and_then(|n| check(n > 0.).map(|()| n)),
            _ => Err(Invalid),
        };
        Selection::Dimensions(side("width")?, side("height")?)
    };
    let body = j.body.read_capped(16 << 20)?;
    f.step(body.len() * 4)?;
    f.reserve(body.len() * 4)?;
    let (outcome, width, height) = match selection {
        Selection::Dimensions(w, h) => (unplot_pdf(&body), w, h),
        Selection::Panel(panel) => {
            let (figure, w, h) = pdf_input::parse_sized_page(&body).map_err(|_| Invalid)?;
            let outcome = match panels(&figure) {
                Ok(charts) => UnplotOutcome::Extracted(Box::new(
                    charts.into_iter().nth(panel as usize).ok_or(Invalid)?,
                )),
                Err(reason) => UnplotOutcome::Refused(reason),
            };
            (outcome, w, h)
        }
    };
    let source = Source {
        id: "chart.pdf",
        digest: &Sha256::digest(&body).to_string(),
        page: 1,
        width,
        height,
    };
    let out = match outcome {
        UnplotOutcome::Extracted(chart) => {
            chart.to_number_graph_json(source).map_err(|_| Invalid)?
        }
        UnplotOutcome::Refused(reason) => {
            let (name, code) = reason.resolution_codes();
            format!(r#"{{"refusal":"{code}","reason":"{name}","detail":"{reason:?}"}}"#)
        }
    };
    f.reserve(out.len())?;
    Ok(out.into_bytes())
}

pub(crate) fn rollover(v: J<'_>) -> Result<String> {
    use weavon_again::{Cell, Number, Pair, Revision, Sheet, Slot, Target, Unit, Workbook};
    shape(v, 3)?;
    let label = string(v, "label")?;
    check(label.len() <= 128)?;
    let num = |s: &str| Number::parse(s, Unit::Dimensionless, 0).map_err(|_| Invalid);
    let book = |row: J<'_>| {
        let period = string(row, "period")?;
        let raw = string(row, "value")?;
        let revision = Revision::new(
            "data.xlsx",
            format!("{period}\0{label}\0{raw}").as_bytes(),
            "press-v1",
        )
        .map_err(|_| Invalid)?;
        let sheet = Sheet::new(
            "Data",
            (1, 1),
            vec![vec![label.into()]],
            vec![vec!["Actual".into()]],
            vec![vec![Cell::Value(num(raw)?)]],
        )
        .map_err(|_| Invalid)?;
        Workbook::new(revision, period, vec![sheet]).map_err(|_| Invalid)
    };
    let mut previous = Vec::new();
    for row in items(field(v, "history")?)? {
        shape(row, 3)?;
        check(previous.len() < 128)?;
        let raw = string(row, "reported")?;
        let revision = Revision::new(
            "report.txt",
            format!("{}\0{label}\0{raw}", string(row, "period")?).as_bytes(),
            "press-v1",
        )
        .map_err(|_| Invalid)?;
        let slot = Slot::new(revision, "metric", 1, label, Target::Level, num(raw)?)
            .map_err(|_| Invalid)?;
        previous.push((slot, book(row)?));
    }
    let pairs = previous
        .iter()
        .map(|(report, workbook)| Pair { report, workbook })
        .collect::<Vec<_>>();
    let row = field(v, "current")?;
    shape(row, 2)?;
    let new = book(row)?;
    let report = pairs.last().ok_or(Invalid)?.report.revision();
    let result = weavon_again::rollover(&pairs, &new, None, report, new.revision());
    Ok(format!(
        r#"{{"resolution":{},"graph":{}}}"#,
        result.resolution.to_json(),
        result.graph.to_json()
    ))
}
