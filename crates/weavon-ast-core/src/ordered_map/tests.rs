use std::panic::{AssertUnwindSafe, catch_unwind};

use super::*;
use crate::MetaValue;

fn key(n: usize) -> Text {
    Text::from(format!("key {n}"))
}

fn numbers(count: usize) -> OrderedMap<usize> {
    (0..count).map(|n| (key(n), n)).collect()
}

fn entries<V: Clone>(map: &OrderedMap<V>) -> Vec<(Text, V)> {
    map.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
}

#[track_caller]
fn check(map: &OrderedMap<usize>, expected: &[(Text, usize)]) {
    assert_eq!(entries(map), expected);
    assert_eq!(map.len(), expected.len());
    assert_eq!(map.is_empty(), expected.is_empty());
    for (key, value) in expected {
        assert_eq!(map.get(key), Some(value));
        assert_eq!(map.get_key_value(key), Some((key, value)));
        assert!(map.contains_key(key));
    }
    assert_eq!(map.get("absent"), None);
    assert!(!map.contains_key(""));
}

struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) as usize % limit
    }
}

#[test]
fn keys_keep_the_order_of_insertion_at_each_size() {
    for count in 0..=70 {
        let mut map = OrderedMap::new();
        let mut expected = Vec::new();
        for n in (0..count).rev() {
            assert_eq!(map.insert(key(n), n), None);
            expected.push((key(n), n));
            check(&map, &expected);
        }
    }
}

#[test]
fn a_new_value_keeps_the_position_of_its_key() {
    for count in [3, 16, 17, 200] {
        let mut map = numbers(count);
        assert_eq!(map.insert(key(1), 900), Some(1));
        let mut expected = entries(&numbers(count));
        expected[1].1 = 900;
        check(&map, &expected);
    }
}

#[test]
fn random_changes_give_the_entries_of_a_plain_list() {
    for (seed, keys) in [(1_u64, 6), (2, 18), (3, 40), (4, 40), (5, 700)] {
        let mut random = Random(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let mut map = OrderedMap::new();
        let mut list: Vec<(Text, usize)> = Vec::new();
        for step in 0..4_000 {
            let key = key(random.below(keys));
            let at = list.iter().position(|(k, _)| *k == key);
            match random.below(100) {
                0..50 => {
                    let old = at.map(|at| mem::replace(&mut list[at].1, step));
                    if at.is_none() {
                        list.push((key.clone(), step));
                    }
                    assert_eq!(map.insert(key, step), old);
                }
                50..65 => assert_eq!(map.remove(&key), at.map(|at| list.remove(at).1)),
                65..75 => assert_eq!(map.remove_entry(&key), at.map(|at| list.remove(at))),
                75..85 => {
                    if at.is_none() {
                        list.push((key.clone(), 0));
                    }
                    let value = at.map_or(0, |at| list[at].1);
                    assert_eq!(*map.entry(key).or_default(), value);
                }
                85..90 => {
                    if let Some(at) = at {
                        list[at].1 += 1;
                    }
                    let found = map.get_mut(&key).map(|value| *value += 1);
                    assert_eq!(found.is_some(), at.is_some());
                }
                90..94 => assert_eq!(map.pop_last(), list.pop()),
                94..98 => {
                    let first = (!list.is_empty()).then(|| list.remove(0));
                    assert_eq!(map.pop_first(), first);
                }
                98 => {
                    let part = random.below(5) + 2;
                    map.retain(|_, value| *value % part != 0);
                    list.retain(|(_, value)| value % part != 0);
                }
                _ => {
                    map.sort_keys();
                    list.sort();
                }
            }
            check(&map, &list);
        }
        assert_eq!(map, list.into_iter().collect());
    }
}

#[test]
fn a_large_map_finds_each_key() {
    let count = 300_000;
    let mut map = numbers(count);
    assert!((0..count).all(|n| map.get(&key(n)) == Some(&n)));
    assert!((count..2 * count).all(|n| !map.contains_key(&key(n))));
    assert!(map.values().copied().eq(0..count));

    map.retain(|_, n| *n % 3 == 0);
    assert!((0..count).all(|n| map.contains_key(&key(n)) == (n % 3 == 0)));
    while map.pop_last().is_some() {}
    assert_eq!(map, OrderedMap::new());
}

#[test]
fn the_last_of_two_equal_keys_wins_at_the_first_position() {
    let pairs = [("a", 1), ("b", 2), ("a", 3)].map(|(k, v)| (Text::from(k), v));
    let expected = [("a", 3), ("b", 2)].map(|(k, v)| (Text::from(k), v));
    let mut extended = OrderedMap::from([("a".into(), 0)]);
    extended.extend(pairs.clone());
    let mut appended = OrderedMap::from([("a".into(), 0)]);
    let mut source: OrderedMap<_> = pairs.clone().into_iter().collect();
    appended.append(&mut source);
    assert!(source.is_empty());
    for map in [OrderedMap::from(pairs), extended, appended] {
        check(&map, &expected);
    }
}

#[test]
fn maps_with_a_different_order_are_not_equal() {
    let (a, b) = ((Text::from("a"), 1), (Text::from("b"), 2));
    let map = OrderedMap::from([a.clone(), b.clone()]);
    let mut other = OrderedMap::from([b.clone(), a.clone()]);
    assert_ne!(map, other);
    assert_ne!(map, OrderedMap::from([a.clone()]));
    other.sort_keys();
    assert_eq!(map, other);
    assert_eq!(map, OrderedMap::from(BTreeMap::from([b, a])));
}

#[test]
fn a_change_of_a_copy_does_not_change_the_first_map() {
    for count in [3, 40] {
        let map = numbers(count);
        let mut copy = map.clone();
        assert_eq!(map, copy);
        copy.remove(&key(0));
        copy.insert(key(count), count);
        check(&map, &entries(&numbers(count)));
        check(&copy, &entries(&numbers(count + 1))[1..]);
        copy.clear();
        check(&copy, &[]);
        copy.insert(key(5), 5);
        check(&copy, &[(key(5), 5)]);
    }
}

#[test]
fn iterators_give_the_entries_from_both_ends() {
    let mut map = numbers(5);
    let mut iter = map.iter();
    assert_eq!(iter.next(), Some((&key(0), &0)));
    assert_eq!(iter.next_back(), Some((&key(4), &4)));
    assert_eq!((iter.len(), iter.clone().count()), (3, 3));
    assert!(iter.rev().map(|(_, n)| *n).eq([3, 2, 1]));

    for (_, value) in &mut map {
        *value *= 10;
    }
    map.values_mut().for_each(|value| *value += 1);
    let values = [1, 11, 21, 31, 41];
    assert!((&map).into_iter().map(|(_, value)| *value).eq(values));
    assert_eq!(map.first_key_value(), Some((&key(0), &1)));
    assert_eq!(map.last_key_value(), Some((&key(4), &41)));
    assert!(map.keys().cloned().eq((0..5).map(key)));
    assert!(map.clone().into_keys().eq((0..5).map(key)));
    assert!(map.clone().into_values().eq(values));
    assert!(map.into_iter().eq((0..5).map(key).zip(values)));
}

#[test]
fn an_entry_reads_changes_adds_and_removes_a_value() {
    for count in [4, 40] {
        let mut map = numbers(count);
        assert_eq!(*map.entry(key(1)).or_insert(50), 1);
        assert_eq!(*map.entry("new".into()).or_insert(50), 50);
        assert_eq!(*map.entry(key(2)).and_modify(|n| *n += 5).or_insert(0), 7);
        assert_eq!(map.entry("other".into()).key(), "other");
        assert!(!map.contains_key("other"));

        let Entry::Occupied(mut entry) = map.entry(key(3)) else {
            panic!("the key is present");
        };
        assert_eq!((entry.key().as_str(), *entry.get()), ("key 3", 3));
        assert_eq!(entry.insert(9), 3);
        assert_eq!(entry.remove_entry(), (key(3), 9));
        let Entry::Vacant(entry) = map.entry(key(3)) else {
            panic!("the key is absent");
        };
        assert_eq!(*entry.insert(8), 8);
        assert_eq!(map.last_key_value(), Some((&key(3), &8)));
        assert_eq!(map.len(), count + 1);
    }
}

#[test]
fn a_panic_in_retain_leaves_a_correct_map() {
    let mut map = numbers(60);
    let mut calls = 0;
    let result = catch_unwind(AssertUnwindSafe(|| {
        map.retain(|_, n| {
            calls += 1;
            assert!(calls < 40, "stop");
            *n % 2 == 0
        });
    }));
    assert!(result.is_err());
    let mut expected = entries(&map);
    check(&map, &expected);
    map.insert("new".into(), 1);
    expected.push(("new".into(), 1));
    check(&map, &expected);
}

#[test]
fn an_index_gives_the_value_of_a_key_or_panics() {
    let map = numbers(2);
    assert_eq!(map["key 1"], 1);
    assert_eq!(map[&key(1)], 1);
    assert_eq!(map[&String::from("key 1")], 1);
    fn value<Q: AsRef<str> + ?Sized>(map: &OrderedMap<usize>, key: &Q) -> usize {
        map[key]
    }
    assert_eq!(value(&map, "key 1"), 1);
    assert_eq!(value(&map, &key(1)), 1);
    assert!(catch_unwind(|| map["absent"]).is_err());
}

#[test]
fn debug_text_shows_the_entries_in_order() {
    let map = OrderedMap::from([("z".into(), 1), ("a".into(), 2)]);
    assert_eq!(format!("{map:?}"), r#"{"z": 1, "a": 2}"#);
}

#[test]
#[cfg(target_pointer_width = "64")]
fn a_map_of_metadata_is_not_larger_than_a_metadata_value() {
    assert_eq!(size_of::<OrderedMap<MetaValue>>(), 32);
    assert_eq!(size_of::<MetaValue>(), 32);
}

#[test]
fn a_map_can_have_keys_of_another_text_type() {
    let mut map: OrderedMap<usize, String> = OrderedMap::default();
    for n in (0..40).rev() {
        map.insert(n.to_string(), n);
    }
    *map.entry("39".to_owned()).or_default() += 1;
    assert_eq!(map.remove("38"), Some(38));
    let mut expected = vec![("39".to_owned(), 40)];
    expected.extend((0..38).rev().map(|n| (n.to_string(), n)));
    assert_eq!(map, expected.into_iter().collect());
    let sorted = BTreeMap::from([("b".to_owned(), 1), ("a".to_owned(), 2)]);
    assert!(OrderedMap::from(sorted).into_keys().eq(["a", "b"]));
}
