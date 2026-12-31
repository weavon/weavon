use crate::cursor::Parse;
use weavon_base::{BoundedVec, Fuel};

type Rule = (&'static str, &'static str);

pub(crate) struct Rules(BoundedVec<Rule>);

impl Rules {
    pub fn load(texts: &[&'static str], fuel: &mut Fuel) -> Parse<Self> {
        let mut rules = BoundedVec::new();
        for text in texts {
            fuel.step(text.len())?;
            let body = text.split_once("\nproductions\n").map_or("", |p| p.1);
            for line in body.lines() {
                rules.push(line.split_once(' ').unwrap_or((line, "")), fuel)?;
            }
        }
        rules.sort_unstable();
        Ok(Self(rules))
    }

    pub fn all(&self, key: &str) -> &[Rule] {
        let from = self.0.partition_point(|r| r.0 < key);
        let tail = self.0.get(from..).unwrap_or_default();
        let len = tail.partition_point(|r| r.0 == key);
        tail.get(..len).unwrap_or_default()
    }

    pub fn select(
        &self,
        key: &str,
        count: usize,
        find: impl Fn(&str, &str) -> Option<bool>,
    ) -> Option<&'static str> {
        self.all(key).iter().map(|r| r.1).find(|rule| {
            let mut found = 0;
            let ok = fields(rule).all(|(name, kind)| {
                let (kind, optional) = kind.strip_prefix('?').map_or((kind, false), |k| (k, true));
                let value = find(name, kind);
                found += usize::from(value.is_some());
                value.unwrap_or(optional)
            });
            ok && found == count
        })
    }
}

pub(crate) fn fields(rule: &'static str) -> impl Iterator<Item = (&'static str, &'static str)> {
    let head = rule.split("> ").next().unwrap_or_default();
    head.split_ascii_whitespace()
        .filter_map(|t| t.split_once('=').filter(|f| !f.0.is_empty()))
}

pub(crate) fn decimal(s: &[u8]) -> Option<u64> {
    if s.is_empty() || s.len() > 1 && s.starts_with(b"0") {
        return None;
    }
    s.iter().try_fold(0u64, |n, b| {
        let digit = b.is_ascii_digit().then(|| u64::from(b - b'0'))?;
        n.checked_mul(10)?.checked_add(digit)
    })
}

pub(crate) fn within(kind: &str, value: u64) -> bool {
    let (from, to) = kind.split_once('-').unwrap_or((kind, kind));
    decimal(from.as_bytes()).is_some_and(|n| n <= value)
        && decimal(to.as_bytes()).is_some_and(|n| value <= n)
}

pub(crate) fn acyclic(edges: &[(usize, usize)], levels: &mut [u8], fuel: &mut Fuel) -> Parse<bool> {
    for _ in 0..16 {
        fuel.step(edges.len())?;
        let mut stable = true;
        for &(from, to) in edges {
            let level = levels.get(from).copied().unwrap_or_default();
            if let Some(next) = levels.get_mut(to).filter(|n| 0 < level && **n <= level) {
                *next = level + 1;
                stable = false;
            }
        }
        if stable {
            return Ok(true);
        }
    }
    Ok(false)
}
