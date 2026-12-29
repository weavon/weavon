//! Tab stops, list labels and list counters.

use weavon_office_layout_rules::numbers::NumberFormat;
use weavon_office_layout_rules::tabs_lists::{
    AbsoluteTabBase, Indents, LEVELS, Label, LabelAlignment, LabelSuffix, Level, List, ListState,
    Ruler, Segment, TabKind, TabStop, add_tab_stops, after_absolute_tab,
};
use weavon_office_layout_rules::units::Twips;

fn stop(position: i64, kind: TabKind) -> TabStop {
    TabStop {
        position: Twips(position),
        kind,
    }
}

fn ruler(stops: &[TabStop], left: i64, first_line: i64) -> Ruler<'_> {
    Ruler {
        stops,
        indents: Indents {
            left: Twips(left),
            right: Twips::ZERO,
            first_line: Twips(first_line),
        },
        ..Ruler::default()
    }
}

fn next(ruler: &Ruler<'_>, position: i64) -> Option<i64> {
    ruler.next_stop(Twips(position)).map(|stop| stop.position.0)
}

#[test]
fn a_tab_goes_to_the_first_custom_stop_beyond_it() {
    let stops = [stop(1000, TabKind::Left), stop(3000, TabKind::Right)];
    let ruler = ruler(&stops, 0, 0);
    assert_eq!(next(&ruler, 0), Some(1000));
    assert_eq!(next(&ruler, 999), Some(1000));
    assert_eq!(next(&ruler, 1000), Some(3000));
}

#[test]
fn default_stops_follow_the_last_custom_stop() {
    let stops = [stop(3000, TabKind::Left)];
    let ruler = ruler(&stops, 0, 0);
    assert_eq!(next(&ruler, 3000), Some(3600));
    assert_eq!(next(&ruler, 3600), Some(4320));
}

#[test]
fn the_left_indent_stops_a_tab_before_it() {
    let far = [stop(2000, TabKind::Left)];
    let near = [stop(1000, TabKind::Left)];
    assert_eq!(next(&ruler(&far, 1440, -1440), 500), Some(1440));
    assert_eq!(next(&ruler(&near, 1440, -1440), 500), Some(1000));
    assert_eq!(next(&ruler(&[], 1500, -1500), 100), Some(1500));
    assert_eq!(next(&ruler(&[], 1500, 0), 1500), Some(2160));
}

#[test]
fn a_bar_stops_no_tab() {
    let stops = [stop(500, TabKind::Bar), stop(900, TabKind::Left)];
    assert_eq!(next(&ruler(&stops, 0, 0), 0), Some(900));
}

#[test]
fn default_stops_go_on_left_of_the_column() {
    assert_eq!(next(&ruler(&[], -2000, 0), -800), Some(-720));
    assert_eq!(next(&ruler(&[], -2000, 0), -720), Some(0));
}

#[test]
fn a_document_without_default_stops_has_none_after_the_last_one() {
    let ruler = Ruler {
        default_tab: Twips::ZERO,
        ..Ruler::default()
    };
    assert_eq!(ruler.next_stop(Twips(100)), None);
    assert_eq!(ruler.after_tab(Twips(100), Segment::default()), Twips(100));
}

#[test]
fn text_aligns_at_the_stop() {
    let segment = Segment {
        width: Twips(500),
        before_point: Twips(200),
    };
    for (kind, start) in [
        (TabKind::Left, 3000),
        (TabKind::Center, 2750),
        (TabKind::Right, 2500),
        (TabKind::Decimal, 2800),
    ] {
        let stops = [stop(3000, kind)];
        let ruler = ruler(&stops, 0, 0);
        assert_eq!(ruler.after_tab(Twips(100), segment), Twips(start));
        let crowded = Twips(start.max(2900));
        assert_eq!(ruler.after_tab(Twips(2900), segment), crowded);
    }
}

#[test]
fn a_later_level_replaces_and_clears_stops() {
    let mut stops = Vec::new();
    add_tab_stops(
        &mut stops,
        &[stop(3000, TabKind::Left), stop(1000, TabKind::Left)],
    );
    add_tab_stops(
        &mut stops,
        &[
            stop(1000, TabKind::Clear),
            stop(3000, TabKind::Right),
            stop(2000, TabKind::Center),
            stop(9000, TabKind::Clear),
        ],
    );
    assert_eq!(
        stops,
        [stop(2000, TabKind::Center), stop(3000, TabKind::Right)]
    );
}

fn placed(
    stops: &[TabStop],
    width: i64,
    alignment: LabelAlignment,
    suffix: LabelSuffix,
) -> (i64, i64) {
    let place = ruler(stops, 720, -360).place_label(&Label {
        width: Twips(width),
        alignment,
        suffix,
    });
    (place.label.0, place.text.0)
}

#[test]
fn text_after_a_label_starts_at_the_indent_or_the_next_stop() {
    let left = LabelAlignment::Left;
    assert_eq!(placed(&[], 200, left, LabelSuffix::Tab), (360, 720));
    assert_eq!(placed(&[], 400, left, LabelSuffix::Tab), (360, 1440));
    let custom = [stop(1000, TabKind::Left)];
    assert_eq!(placed(&custom, 400, left, LabelSuffix::Tab), (360, 1000));
    let before = [stop(600, TabKind::Left)];
    assert_eq!(placed(&before, 200, left, LabelSuffix::Tab), (360, 600));
}

#[test]
fn a_label_can_end_with_a_space_or_nothing() {
    let left = LabelAlignment::Left;
    assert_eq!(
        placed(&[], 200, left, LabelSuffix::Space(Twips(50))),
        (360, 610)
    );
    assert_eq!(placed(&[], 200, left, LabelSuffix::Nothing), (360, 560));
}

#[test]
fn a_label_can_end_or_center_at_the_start_of_the_line() {
    let tab = LabelSuffix::Tab;
    assert_eq!(placed(&[], 200, LabelAlignment::Right, tab), (160, 720));
    assert_eq!(placed(&[], 200, LabelAlignment::Center, tab), (260, 720));
}

#[test]
fn an_absolute_tab_ignores_the_stops() {
    let indents = Indents {
        left: Twips(500),
        right: Twips(300),
        first_line: Twips::ZERO,
    };
    let segment = Segment {
        width: Twips(1000),
        before_point: Twips(1000),
    };
    let start = |position, kind, base| {
        after_absolute_tab(Twips(position), kind, base, indents, Twips(9000), segment)
            .map(|start| start.0)
    };
    assert_eq!(
        start(0, TabKind::Center, AbsoluteTabBase::Margin),
        Some(4000)
    );
    assert_eq!(
        start(0, TabKind::Right, AbsoluteTabBase::Margin),
        Some(8000)
    );
    assert_eq!(
        start(0, TabKind::Right, AbsoluteTabBase::Indent),
        Some(7700)
    );
    assert_eq!(start(0, TabKind::Left, AbsoluteTabBase::Indent), Some(500));
    assert_eq!(start(8500, TabKind::Right, AbsoluteTabBase::Margin), None);
}

fn level(format: NumberFormat, text: &str) -> Level {
    Level {
        start: 1,
        format,
        text: text.to_owned(),
        ..Level::default()
    }
}

/// `1.`, `1.a` and `(i)`.
fn outline() -> List {
    List {
        id: 1,
        shared: 1,
        levels: vec![
            level(NumberFormat::Decimal, "%1."),
            level(NumberFormat::LowerLetter, "%1.%2"),
            level(NumberFormat::LowerRoman, "(%3)"),
        ],
        ..List::default()
    }
}

fn labels(list: &List, levels: &[usize]) -> Vec<String> {
    let mut state = ListState::default();
    levels
        .iter()
        .filter_map(|level| state.next_label(list, *level))
        .collect()
}

#[test]
fn a_higher_level_restarts_the_levels_below_it() {
    assert_eq!(
        labels(&outline(), &[0, 1, 1, 2, 0, 1, 2, 2]),
        ["1.", "1.a", "1.b", "(i)", "2.", "2.a", "(i)", "(ii)"]
    );
}

#[test]
fn a_level_that_no_paragraph_used_counts_as_its_first_number() {
    assert_eq!(labels(&outline(), &[1, 0, 1]), ["1.a", "2.", "2.a"]);
}

#[test]
fn a_level_can_go_on_after_higher_levels() {
    let mut list = outline();
    list.levels[1].restart = Some(0);
    assert_eq!(
        labels(&list, &[0, 1, 1, 0, 1]),
        ["1.", "1.a", "1.b", "2.", "2.c"]
    );
    let mut list = outline();
    list.levels[2].restart = Some(1);
    assert_eq!(
        labels(&list, &[0, 1, 2, 1, 2, 0, 1, 2]),
        ["1.", "1.a", "(i)", "1.b", "(ii)", "2.", "2.a", "(i)"]
    );
}

#[test]
fn a_legal_level_writes_every_number_in_digits() {
    let mut list = outline();
    list.levels[0].format = NumberFormat::UpperRoman;
    assert_eq!(labels(&list, &[0, 1]), ["I.", "I.a"]);
    list.levels[1].legal = true;
    assert_eq!(labels(&list, &[0, 1]), ["I.", "1.1"]);
}

#[test]
fn lists_with_one_abstract_list_count_on_together() {
    let (first, mut second) = (outline(), outline());
    second.id = 2;
    let mut state = ListState::default();
    let mut label = |list: &List| state.next_label(list, 0).unwrap_or_default();
    assert_eq!(
        [label(&first), label(&first), label(&second)],
        ["1.", "2.", "3."]
    );
}

#[test]
fn a_start_override_counts_once() {
    let (first, mut second) = (outline(), outline());
    second.id = 2;
    second.start_overrides[0] = Some(5);
    let mut state = ListState::default();
    let mut label = |list: &List| state.next_label(list, 0).unwrap_or_default();
    let shown = [
        label(&first),
        label(&second),
        label(&second),
        label(&first),
        label(&second),
    ];
    assert_eq!(shown, ["1.", "5.", "6.", "7.", "8."]);
}

#[test]
fn a_level_that_the_list_lacks_has_no_label() {
    let mut state = ListState::default();
    assert_eq!(state.next_label(&outline(), 3), None);
    assert_eq!(state.next_label(&outline(), LEVELS), None);
}

#[test]
fn a_lower_level_uses_the_start_override_of_its_parent_once() {
    let mut list = outline();
    list.start_overrides[0] = Some(5);
    assert_eq!(labels(&list, &[1, 1, 0, 1]), ["5.a", "5.b", "6.", "6.a"]);
}

#[test]
fn a_label_ignores_references_to_lower_levels_even_when_they_keep_counting() {
    let mut list = outline();
    list.levels[0].text = "%1.%2".into();
    list.levels[1].restart = Some(0);
    assert_eq!(labels(&list, &[0, 1, 0, 1]), ["1.", "1.a", "2.", "2.b"]);
}

#[test]
fn no_default_tab_exists_past_the_last_representable_position() {
    for step in [1, 720] {
        let ruler = Ruler {
            default_tab: Twips(step),
            ..Ruler::default()
        };
        assert_eq!(ruler.next_stop(Twips(i64::MAX)), None);
    }
}

#[test]
fn negative_widths_do_not_move_the_text_past_the_stop() {
    let stops = [TabStop {
        position: Twips(900),
        kind: TabKind::Right,
    }];
    let ruler = Ruler {
        stops: &stops,
        ..Ruler::default()
    };
    assert_eq!(
        ruler.after_tab(
            Twips(0),
            Segment {
                width: Twips(-120),
                ..Segment::default()
            }
        ),
        Twips(900)
    );
    let label = Label {
        width: Twips(-120),
        suffix: LabelSuffix::Space(Twips(-10)),
        ..Label::default()
    };
    assert_eq!(ruler.place_label(&label).text, Twips::ZERO);
}
