use weavon_base::Fuel;
use weavon_current_engine::*;
use weavon_norm::*;

pub fn fuel() -> Fuel {
    Fuel::new(512 << 20, 250_000_000, 96)
}
pub fn date(s: &str) -> Date {
    Date::new(s).unwrap()
}
pub fn document(name: &str, text: &str) -> Document {
    Document::new(SourceId::new(name).unwrap(), text.into())
}
pub fn room(text: &str, vars: &[(&str, Type)]) -> Room {
    let mut r = Room::new(
        Baseline {
            document: document("agreement.txt", text),
            text_date: Some(date("2026-01-01")),
            applied_through: None,
        },
        date("2026-11-30"),
    );
    r.variables = vars
        .iter()
        .map(|(s, t)| (s.to_string(), t.clone()))
        .collect();
    r
}
pub fn event(name: &str, facts: &[(&str, &str)], guards: &[&str]) -> Event {
    Event {
        day: date("2026-11-30"),
        name: name.into(),
        facts: facts
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
        guards: guards.iter().map(|s| s.to_string()).collect(),
    }
}
pub fn run(r: &Room, f: &mut Fuel) -> Box<Report> {
    match analyze(r, f).unwrap() {
        NormOutcome::Complete(report) => report,
        other => panic!("{other:?}"),
    }
}
