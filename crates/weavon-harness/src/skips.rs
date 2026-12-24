use std::collections::BTreeMap;

use crate::Session;
use crate::cases::UnitKind;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
struct Count {
    units: usize,
    writer_skipped: usize,
}

impl Count {
    fn add(&mut self, other: Count) {
        self.units += other.units;
        self.writer_skipped += other.writer_skipped;
    }
}

pub(crate) struct WriterSkips {
    allowed: usize,
    suites: BTreeMap<String, BTreeMap<String, Count>>,
}

impl WriterSkips {
    pub(crate) fn of(session: &Session) -> WriterSkips {
        let mut suites: BTreeMap<String, BTreeMap<String, Count>> = BTreeMap::new();
        for unit in &session.units {
            let suite = unit.file_key.split('/').next().unwrap_or_default();
            let writers = suites.entry(suite.to_owned()).or_default();
            if unit.kind == UnitKind::Write {
                let writer = unit.to.clone().unwrap_or_default();
                writers.entry(writer).or_default().add(Count {
                    units: 1,
                    writer_skipped: usize::from(session.stdin(unit).is_none()),
                });
            }
        }
        WriterSkips {
            allowed: session.config.allow_writer_skips,
            suites,
        }
    }

    /// Prints the cause when it returns false.
    pub(crate) fn check_limit(&self) -> bool {
        let skipped = self.total().writer_skipped;
        if skipped > self.allowed {
            println!(
                "harness: FAILED, {skipped} write units have no document tree of the oracle, and --allow-writer-skips permits {}. When the reader rejects the input of a case, give the case reader_error = true.",
                self.allowed
            );
        }
        skipped <= self.allowed
    }

    fn total(&self) -> Count {
        sum(self.suites.values().flat_map(BTreeMap::values))
    }

    pub(crate) fn print(&self) {
        let total = self.total();
        println!(
            "harness: writer_skipped={} of {} write units, {} allowed",
            total.writer_skipped, total.units, self.allowed
        );
        let by_suite = self
            .suites
            .iter()
            .map(|(suite, writers)| (suite.as_str(), sum(writers.values())));
        println!("harness: writer_skipped by suite: {}", list(by_suite));
        let mut writers: BTreeMap<&str, Count> = BTreeMap::new();
        for (writer, count) in self.suites.values().flatten() {
            writers.entry(writer).or_default().add(*count);
        }
        println!("harness: writer_skipped by writer: {}", list(writers));
    }

    pub(crate) fn report(&self) -> serde_json::Value {
        serde_json::json!({
            "total": self.total().writer_skipped,
            "allowed": self.allowed,
            "suites": self.suites,
        })
    }
}

fn sum<'a>(counts: impl IntoIterator<Item = &'a Count>) -> Count {
    let mut total = Count::default();
    for count in counts {
        total.add(*count);
    }
    total
}

fn list<'a>(counts: impl IntoIterator<Item = (&'a str, Count)>) -> String {
    let fields: Vec<String> = counts
        .into_iter()
        .map(|(name, count)| format!("{name}={}", count.writer_skipped))
        .collect();
    if fields.is_empty() {
        return "none".to_owned();
    }
    fields.join(" ")
}
