use super::*;

const LIMITS: SearchLimits = SearchLimits {
    max_edit_distance: 1024,
    max_work: 20_000_000,
};

fn budget(check: &mut dyn FnMut() -> bool) -> Budget<'_> {
    Budget::new(200_000_000, check)
}

#[test]
fn myers_stops_at_its_budget() {
    let mut yes = || true;
    let mut full = budget(&mut yes);
    assert_eq!(myers(3_000, 3_000, LIMITS, &mut full, |_, _| false), None);
    let edits = myers(3, 2, LIMITS, &mut full, |_, _| false).unwrap();
    assert_eq!(edits.iter().filter(|e| **e == Edit::Old).count(), 3);
    assert_eq!(edits.iter().filter(|e| **e == Edit::New).count(), 2);
    assert_eq!(myers(0, 0, LIMITS, &mut full, |_, _| true), Some(vec![]));
}

#[test]
fn the_shared_budget_stops_each_later_search() {
    let mut yes = || true;
    let mut shared = Budget::new(100, &mut yes);
    assert!(myers(3, 2, LIMITS, &mut shared, |_, _| false).is_some());
    assert_eq!(myers(50, 50, LIMITS, &mut shared, |_, _| false), None);
    assert!(shared.is_empty());
    assert_eq!(myers(3, 2, LIMITS, &mut shared, |_, _| false), None);
    assert!(!shared.stopped());
}

#[test]
fn myers_finds_a_shortest_edit_script() {
    let mut seed: u64 = 7;
    let mut next = move |limit: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) % limit
    };
    for _ in 0..200 {
        let a: Vec<u64> = (0..next(30)).map(|_| next(4)).collect();
        let b: Vec<u64> = (0..next(30)).map(|_| next(4)).collect();
        let mut yes = || true;
        let edits = myers(a.len(), b.len(), LIMITS, &mut budget(&mut yes), |i, j| {
            a[i] == b[j]
        })
        .unwrap();
        let (mut i, mut j, mut same) = (0, 0, 0);
        for edit in &edits {
            match edit {
                Edit::Same => {
                    assert_eq!(a[i], b[j]);
                    i += 1;
                    j += 1;
                    same += 1;
                }
                Edit::Old => i += 1,
                Edit::New => j += 1,
            }
        }
        assert_eq!((i, j), (a.len(), b.len()));
        let mut table = vec![vec![0usize; b.len() + 1]; a.len() + 1];
        for x in (0..a.len()).rev() {
            for y in (0..b.len()).rev() {
                table[x][y] = if a[x] == b[y] {
                    table[x + 1][y + 1] + 1
                } else {
                    table[x + 1][y].max(table[x][y + 1])
                };
            }
        }
        assert_eq!(same, table[0][0], "{a:?} {b:?}");
    }
}

fn para_with_note(note: &str) -> Block {
    Block::Para(vec![
        Inline::Str("Host".into()),
        Inline::Note(vec![Block::Para(vec![Inline::Str(note.into())])]),
    ])
}

#[test]
fn a_note_mark_key_ignores_the_note_body() {
    let (one, two) = (para_with_note("first"), para_with_note("second"));
    assert_eq!(key(&one, NoteBodies::Mark), key(&two, NoteBodies::Mark));
    assert_ne!(key(&one, NoteBodies::Hash), key(&two, NoteBodies::Hash));
    let plain = Block::Para(vec![Inline::Str("Host".into())]);
    assert_ne!(key(&one, NoteBodies::Mark), key(&plain, NoteBodies::Mark));
}

#[test]
fn spaceless_words_give_bigrams_and_spaced_words_give_words() {
    let mut tokens = Vec::new();
    let count = add_words("会议 review", |hash| tokens.push(hash));
    assert_eq!(count, 3);
    assert_eq!(tokens.len(), 2);
    let a: HashSet<u64> = tokens.iter().copied().collect();
    assert_eq!(dice_percent(&a, &a), 100);
    assert_eq!(dice_percent(&HashSet::new(), &HashSet::new()), 100);
}
