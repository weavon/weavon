//! The requests for tabs, list labels and list counters.

use weavon_office_layout_rules::numbers::NumberFormat;
use weavon_office_layout_rules::tabs_lists::{
    Indents, LEVELS, Label, LabelAlignment, LabelSuffix, Level, List, ListState, Ruler, Segment,
    TabKind, TabStop, add_tab_stops,
};
use weavon_office_layout_rules::units::Twips;

use super::args::{int, twips};

/// The stops of the cascade as `kind:position`, in the order of the levels.
fn stops(field: Option<&&str>) -> Vec<TabStop> {
    let mut stops = Vec::new();
    for item in field.into_iter().flat_map(|text| text.split(',')) {
        let Some((kind, position)) = item.split_once(':') else {
            continue;
        };
        let kind = match kind {
            "center" => TabKind::Center,
            "right" | "end" => TabKind::Right,
            "decimal" => TabKind::Decimal,
            "bar" => TabKind::Bar,
            "clear" => TabKind::Clear,
            _ => TabKind::Left,
        };
        let position = Twips(int(Some(&position)));
        add_tab_stops(&mut stops, &[TabStop { position, kind }]);
    }
    stops
}

fn indents(fields: &[&str]) -> Indents {
    Indents {
        left: Twips(int(fields.get(3))),
        right: Twips(int(fields.get(4))),
        first_line: Twips(int(fields.get(5))),
    }
}

/// `tab stops default left right first-line position width before-point`. The answer has the
/// start of the text after the tab, and the kind and the place of the stop.
pub(crate) fn tab(fields: &[&str]) -> String {
    let stops = stops(fields.get(1));
    let ruler = Ruler {
        stops: &stops,
        default_tab: Twips(int(fields.get(2))),
        indents: indents(fields),
    };
    let position = Twips(int(fields.get(6)));
    let segment = Segment {
        width: Twips(int(fields.get(7))),
        before_point: Twips(int(fields.get(8))),
    };
    let start = ruler.after_tab(position, segment).0;
    let kind = match ruler.next_stop(position) {
        None => "none".to_owned(),
        Some(stop) if stops.contains(&stop) => format!("{:?}", stop.kind).to_lowercase(),
        Some(stop) if stop.position == ruler.indents.left => "indent".to_owned(),
        Some(_) => "default".to_owned(),
    };
    format!("{start}\t{kind}")
}

/// `label stops default left right first-line width alignment suffix space`. The answer has the
/// left edges of the label and of the text.
pub(crate) fn label(fields: &[&str]) -> String {
    let stops = stops(fields.get(1));
    let ruler = Ruler {
        stops: &stops,
        default_tab: Twips(int(fields.get(2))),
        indents: indents(fields),
    };
    let place = ruler.place_label(&Label {
        width: Twips(int(fields.get(6))),
        alignment: match fields.get(7) {
            Some(&"center") => LabelAlignment::Center,
            Some(&"right" | &"end") => LabelAlignment::Right,
            _ => LabelAlignment::Left,
        },
        suffix: match fields.get(8) {
            Some(&"space") => LabelSuffix::Space(twips(fields.get(9)).unwrap_or_default()),
            Some(&"nothing") => LabelSuffix::Nothing,
            _ => LabelSuffix::Tab,
        },
    });
    format!("{}\t{}", place.label.0, place.text.0)
}

/// `lists`, then `list id shared` with its `level start format restart legal text` and
/// `override level start` lines, then `paragraph id level` lines, up to an `end` line. The
/// answer has the label of each paragraph.
pub(crate) fn lists<'a>(lines: &mut impl Iterator<Item = &'a str>) -> String {
    let mut lists: Vec<List> = Vec::new();
    let mut state = ListState::default();
    let mut labels = Vec::new();
    for line in lines.take_while(|line| *line != "end") {
        let f: Vec<&str> = line.split('\t').collect();
        let index = |place| usize::try_from(int(f.get(place))).unwrap_or(LEVELS);
        match f.first().copied() {
            Some("list") => lists.push(List {
                id: int(f.get(1)),
                shared: int(f.get(2)),
                ..List::default()
            }),
            Some("level") => {
                if let Some(list) = lists.last_mut() {
                    list.levels.push(Level {
                        start: int(f.get(1)),
                        format: f
                            .get(2)
                            .and_then(|name| NumberFormat::from_name(name))
                            .unwrap_or_default(),
                        restart: f.get(3).and_then(|text| text.parse().ok()),
                        legal: f.get(4) == Some(&"1"),
                        text: f.get(5).copied().unwrap_or_default().to_owned(),
                    });
                }
            }
            Some("override") => {
                let slot = lists
                    .last_mut()
                    .and_then(|list| list.start_overrides.get_mut(index(1)));
                if let Some(slot) = slot {
                    *slot = Some(int(f.get(2)));
                }
            }
            Some("paragraph") => {
                let id = int(f.get(1));
                let list = lists.iter().find(|list| list.id == id);
                let label = list.and_then(|list| state.next_label(list, index(2)));
                labels.push(label.unwrap_or_else(|| "?".to_owned()));
            }
            _ => {}
        }
    }
    labels.join("\t")
}
