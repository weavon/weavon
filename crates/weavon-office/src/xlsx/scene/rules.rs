//! The conditional formats of a sheet that depend on fixed values and on the
//! values of the cells.

use std::cmp::Ordering;

use weavon_scene::{CellIcon, Color, ColorRef, DataBar, Paint};

use super::styles::part;
use super::*;

type Test = Box<dyn Fn(&Source) -> bool>;

/// A value to compare. Excel sorts numbers before text, and text before
/// logical values.
#[derive(Clone, PartialEq, PartialOrd)]
enum Value {
    Number(f64),
    Text(String),
    Bool(bool),
}

impl Value {
    fn of(cell: &Source) -> Option<Self> {
        Some(match cell.value {
            CellValue::Number { value } => Self::Number(value),
            CellValue::Bool { value } => Self::Bool(value),
            CellValue::Blank => Self::Number(0.0),
            CellValue::Text => Self::Text(cell.text().to_lowercase()),
            _ => return None,
        })
    }

    #[cold]
    #[inline(never)]
    fn read(formula: &str, cells: &[Source]) -> Option<Self> {
        let formula = formula.trim();
        if let Some(text) = formula
            .strip_prefix('"')
            .and_then(|text| text.strip_suffix('"'))
        {
            return Some(Self::Text(text.replace("\"\"", "\"").to_lowercase()));
        }
        if let Some(number) = weavon_data::parse_f64(formula).filter(|n| n.is_finite()) {
            return Some(Self::Number(number));
        }
        if formula.eq_ignore_ascii_case("true") || formula.eq_ignore_ascii_case("false") {
            return Some(Self::Bool(formula.len() == 4));
        }
        let (col, row) = formula.strip_prefix('$')?.split_once('$')?;
        let (row, col) = coordinate(&weavon_data::concat2(col, row))?;
        let pos = cell_pos(row, col)?;
        match cells.binary_search_by_key(&pos, |cell| cell.pos) {
            Ok(at) => Self::of(cells.at(at)),
            Err(_) => Some(Self::Number(0.0)),
        }
    }
}

struct Rule<'a> {
    element: &'a XmlElement,
    priority: i32,
    ranges: &'a str,
}

/// The changes of each cell. The strongest rule gives each property.
#[cold]
#[inline(never)]
pub(super) fn changes(
    root: &XmlElement,
    ns: &str,
    cells: &[Source],
    styles: &Styles,
    budget: &mut Budget,
) -> Result<Vec<Option<Box<Change>>>> {
    budget.take(cells.len(), size_of::<Option<Box<Change>>>() + 1)?;
    let mut changes: Vec<Option<Box<Change>>> = Vec::new();
    changes.resize_with(cells.len(), || None);
    let mut rules = Vec::new();
    for format in children(Some(root), ns, "conditionalFormatting") {
        let ranges = format.attr_unqualified("sqref").unwrap_or_default();
        for element in children(Some(format), ns, "cfRule") {
            budget.take(1, size_of::<Rule<'_>>())?;
            let priority = element.attr_unqualified("priority");
            rules.push(Rule {
                element,
                priority: priority
                    .and_then(weavon_data::parse_i32)
                    .unwrap_or(i32::MAX),
                ranges,
            });
        }
    }
    rules.sort_cold_by_key(|rule| rule.priority);
    let mut stopped = vec![false; if rules.is_empty() { 0 } else { cells.len() }];
    for Rule {
        element, ranges, ..
    } in rules
    {
        let members = members(ranges, cells, budget)?;
        let numbers = Numbers::new(&members, cells);
        let visual = Visual::new(element, ns, &numbers, styles);
        let test = match visual {
            None => test(element, ns, cells, &members, &numbers),
            Some(_) => None,
        };
        let format = index(element, "dxfId");
        let stop = flag(element, "stopIfTrue");
        for at in members {
            let cell = cells.at(at);
            let change = changes.at_mut(at);
            let hit = match cell.value {
                CellValue::Number { .. } if visual.is_some() => true,
                _ => test.as_ref().is_some_and(|test| test(cell)),
            };
            if !hit || stopped.copy_at(at) {
                continue;
            }
            let size = if change.is_none() {
                size_of::<Change>()
            } else {
                size_of::<usize>()
            };
            budget.take(1, size)?;
            let change = change.get_or_insert_default();
            match (&visual, cell.value) {
                (Some(visual), CellValue::Number { value }) => visual.apply(value, change),
                _ => change.formats.extend(format),
            }
            *stopped.at_mut(at) = stop;
        }
    }
    Ok(changes)
}

#[cold]
#[inline(never)]
fn members(ranges: &str, cells: &[Source], budget: &mut Budget) -> Result<Vec<usize>> {
    let mut members = Vec::new();
    for range in ranges.split_ascii_whitespace().filter_map(range) {
        let start = cells.partition_point(|cell| cell.pos.row < range.rows.first());
        let end = cells.partition_point(|cell| cell.pos.row <= range.rows.last());
        budget.test(end - start + 1)?;
        for at in start..end {
            let cell = cells.at(at);
            if range.contains(cell.pos) {
                budget.test(cell.runs.iter().map(|(text, _)| text.len()).sum())?;
                members.push(at);
            }
        }
    }
    members.sort_cold();
    members.keep_runs(|a, b| a == b);
    Ok(members)
}

/// The numbers of the cells of a rule, in order.
struct Numbers(Vec<f64>);

impl Numbers {
    fn new(members: &[usize], cells: &[Source]) -> Self {
        let mut sorted = Vec::new();
        for at in members {
            if let CellValue::Number { value } = cells.at(*at).value {
                sorted.push(value);
            }
        }
        sorted.sort_cold_by(f64::total_cmp);
        Self(sorted)
    }

    #[cold]
    #[inline(never)]
    fn limit(&self, element: &XmlElement) -> Option<f64> {
        let (low, high) = (*self.0.first()?, *self.0.last()?);
        let number = attr_f64(element, "val");
        Some(match element.attr_unqualified("type")? {
            "min" => low,
            "max" => high,
            "num" | "formula" => number?,
            "percent" => low + (high - low) * number? / 100.0,
            "percentile" => {
                let place = (self.0.len() - 1) as f64 * number?.clamp(0.0, 100.0) / 100.0;
                let below = self.0.copy_at(place.floor() as usize);
                let above = self.0.copy_at(place.ceil() as usize);
                below + (above - below) * place.fract()
            }
            _ => return None,
        })
    }
}

struct Limit {
    value: f64,
    /// A number at the limit does not reach the limit (`gte="0"`).
    is_open: bool,
}

/// A colour scale, a data bar or an icon set.
struct Visual<'a> {
    element: &'a XmlElement,
    limits: Vec<Limit>,
    colors: Vec<ColorRef>,
}

impl<'a> Visual<'a> {
    #[cold]
    #[inline(never)]
    fn new(rule: &'a XmlElement, ns: &str, numbers: &Numbers, styles: &Styles) -> Option<Self> {
        let element = rule.elements().find(|child| {
            matches!(
                child.name.local.as_str(),
                "colorScale" | "dataBar" | "iconSet"
            )
        })?;
        let mut limits = Vec::new();
        for limit in children(Some(element), ns, "cfvo") {
            limits.push(Limit {
                value: numbers.limit(limit)?,
                is_open: limit.attr_unqualified("gte").and_then(parse_excel_bool) == Some(false),
            });
        }
        let mut colors = Vec::new();
        for color in children(Some(element), ns, "color") {
            colors.push(styles.color(color));
        }
        (limits.len() >= 2).then_some(Self {
            element,
            limits,
            colors,
        })
    }

    #[cold]
    #[inline(never)]
    fn apply(&self, value: f64, change: &mut Change) {
        let percent = |name, default| f64::from(attr_u32(self.element, name).unwrap_or(default));
        // The number of limits after the first one that the value reaches.
        let mut reached = 0;
        for limit in self.limits.iter().skip(1) {
            if value > limit.value || value == limit.value && !limit.is_open {
                reached += 1;
            }
        }
        let last = self.limits.len() - 1;
        let from = reached.min(last - 1);
        let (low, high) = (self.limits.at(from).value, self.limits.at(from + 1).value);
        let place = if high > low {
            ((value - low) / (high - low)).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let is_new = match (self.element.name.local.as_str(), self.colors.as_slice()) {
            ("dataBar", [color, ..]) if change.bar.is_none() => {
                let (short, long) = (percent("minLength", 10), percent("maxLength", 90));
                let end = part((short + place * (long - short)) / 100.0);
                let mut bar = DataBar::new(Default::default(), end, Paint::new(*color));
                bar.gradient = true;
                change.bar = Some(bar);
                true
            }
            ("iconSet", _) if change.icon.is_none() => {
                let set = self.element.attr_unqualified("iconSet");
                let index = if flag(self.element, "reverse") {
                    last - reached
                } else {
                    reached
                };
                let set = text_from(set.unwrap_or("3TrafficLights1"));
                change.icon = Some(CellIcon::new(set, index.min(4) as u8));
                true
            }
            ("colorScale", colors) if change.scale.is_none() => {
                if let (Some(ColorRef::Rgb { color: a }), Some(ColorRef::Rgb { color: b })) =
                    (colors.get(from), colors.get(from + 1))
                {
                    let mix = |a: u8, b: u8| {
                        (f64::from(a) + (f64::from(b) - f64::from(a)) * place).round() as u8
                    };
                    let color = Color::rgb(mix(a.r, b.r), mix(a.g, b.g), mix(a.b, b.b));
                    change.scale = Some((change.formats.len(), color));
                }
                false
            }
            _ => false,
        };
        let shows = self.element.attr_unqualified("showValue");
        change.hide_text |= is_new && shows.and_then(parse_excel_bool) == Some(false);
    }
}

/// The test of a rule that gives a format. `None` for a rule that the reader
/// does not evaluate.
#[cold]
#[inline(never)]
fn test(
    rule: &XmlElement,
    ns: &str,
    cells: &[Source],
    members: &[usize],
    numbers: &Numbers,
) -> Option<Test> {
    let kind = rule.attr_unqualified("type")?;
    Some(weavon_ast::match_name! { kind,
        "cellIs" => {
            let formulas = children(Some(rule), ns, "formula");
            let value = |at: usize| Value::read(&formulas.get(at)?.text(), cells);
            compare(rule.attr_unqualified("operator")?, value(0)?, value(1))?
        },
        "containsText" | "notContainsText" | "beginsWith" | "endsWith" => {
            let find: fn(&str, &str) -> bool = match kind {
                "containsText" => |text, part| text.contains(part),
                "notContainsText" => |text, part| !text.contains(part),
                "beginsWith" => |text, part| text.starts_with(part),
                _ => |text, part| text.ends_with(part),
            };
            let part = rule.attr_unqualified("text").unwrap_or_default().to_lowercase();
            Box::new(move |cell| find(&cell.text().to_lowercase(), &part))
        },
        "containsBlanks" | "notContainsBlanks" | "containsErrors" | "notContainsErrors" => {
            let blanks = kind.ends_with("Blanks");
            let wanted = kind.starts_with('c');
            Box::new(move |cell| {
                let found = if blanks {
                    cell.text().trim().is_empty()
                } else {
                    cell.value == CellValue::Error
                };
                found == wanted
            })
        },
        "duplicateValues" | "uniqueValues" => {
            let wanted = kind == "uniqueValues";
            let mut unique: HashMap<String, bool> = HashMap::new();
            for at in members {
                let text = cells.at(*at).text().to_lowercase();
                unique.entry(text).and_modify(|unique| *unique = false).or_insert(true);
            }
            Box::new(move |cell| {
                cell.value != CellValue::Blank
                    && unique.get(&cell.text().to_lowercase()) == Some(&wanted)
            })
        },
        "top10" => {
            let rank = index(rule, "rank")?;
            let all = numbers.0.len();
            let count = if flag(rule, "percent") {
                (all.saturating_mul(rank) / 100).max(1)
            } else {
                rank
            };
            let count = count.min(all);
            let bottom = flag(rule, "bottom");
            let place = if bottom { count.checked_sub(1)? } else { all - count };
            let limit = *numbers.0.get(place)?;
            on_number(move |value| if bottom { value <= limit } else { value >= limit })
        },
        "aboveAverage" => {
            if index(rule, "stdDev").is_some_and(|n| n > 0) || numbers.0.is_empty() {
                return None;
            }
            let mean = numbers.0.iter().sum::<f64>() / numbers.0.len() as f64;
            let below = rule.attr_unqualified("aboveAverage").and_then(parse_excel_bool)
                == Some(false);
            let equal = flag(rule, "equalAverage");
            on_number(move |value| {
                equal && value == mean || if below { value < mean } else { value > mean }
            })
        },
        _ => return None,
    })
}

fn on_number(test: impl Fn(f64) -> bool + 'static) -> Test {
    Box::new(move |cell| matches!(cell.value, CellValue::Number { value } if test(value)))
}

#[cold]
#[inline(never)]
fn compare(operator: &str, first: Value, second: Option<Value>) -> Option<Test> {
    let accepts: fn(Ordering) -> bool = weavon_ast::match_name! { operator,
        "lessThan" => Ordering::is_lt,
        "lessThanOrEqual" => Ordering::is_le,
        "equal" => Ordering::is_eq,
        "notEqual" => Ordering::is_ne,
        "greaterThanOrEqual" => Ordering::is_ge,
        "greaterThan" => Ordering::is_gt,
        "between" | "notBetween" => {
            let second = second?;
            let (low, high) = if first <= second { (first, second) } else { (second, first) };
            let inside = operator == "between";
            return Some(Box::new(move |cell| {
                Value::of(cell).is_some_and(|value| (low <= value && value <= high) == inside)
            }));
        },
        _ => return None,
    };
    Some(Box::new(move |cell| {
        Value::of(cell)
            .and_then(|value| value.partial_cmp(&first))
            .is_some_and(accepts)
    }))
}
