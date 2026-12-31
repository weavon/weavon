//! Writers that the system kills. A killed process runs no destructor, so its
//! lock file, its candidate and its records stay as they are.
use crate::common::*;
use std::{
    io::{BufRead, BufReader},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::Arc,
    thread,
    time::Duration,
};
use weavon_change_set::*;

const ROOT: &str = "CHANGE_SET_KILL_ROOT";
const AT: &str = "CHANGE_SET_KILL_AT";

/// The body of the child process. It does nothing in a normal test run.
#[test]
fn child() {
    let (Some(root), Ok(at)) = (std::env::var_os(ROOT), std::env::var(AT)) else {
        return;
    };
    let world = World::Fs(Arc::new(TempRoot(PathBuf::from(root))));
    let at: usize = at.parse().unwrap();
    let mut count = 0;
    let edit = Edit::new(&world.pin(), "edit");
    let probe = world.probe(move |when, label| {
        if when == When::After {
            if count == at {
                println!("\nreached {label}");
                loop {
                    thread::sleep(Duration::from_secs(1));
                }
            }
            count += 1;
        }
        Act::Go
    });
    edit.commit(&mut Managed::open(probe, &mut fuel()).unwrap())
        .unwrap();
    println!("\nfinished");
    std::process::exit(0);
}

/// Start a child that stops after operation `at`. Returns what it reached.
fn child_at(world: &World, at: usize) -> (Child, String) {
    let World::Fs(root) = world else {
        unreachable!("a child process needs a directory")
    };
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "kill::child", "--nocapture"])
        .env(ROOT, &root.0)
        .env(AT, at.to_string())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let reached = lines
        .find_map(|line| {
            let line = line.unwrap();
            (line.starts_with("reached") || line == "finished").then_some(line)
        })
        .unwrap();
    (child, reached)
}

/// One part of the operations, so that the parts run in parallel.
fn kill_after_each_operation(part: usize) {
    for at in (part..).step_by(4) {
        let world = World::fs();
        let edit = Edit::new(&pin(&mut world.create_at(7)), "edit");
        let (mut child, reached) = child_at(&world, at);
        child.kill().unwrap();
        child.wait().unwrap();
        if reached == "finished" {
            assert!(at > 60, "the child has only {at} operations");
            return;
        }
        let published = world.pin().generation() == 8;
        let found = world.open().recover(PROJECT, edit.binding(), &mut fuel());
        assert_eq!(found, Ok(published.then(|| edit.expected())), "{reached}");
        if reached == "reached link heads/8" {
            assert!(published);
        }
        assert_eq!(
            edit.commit(&mut world.open()),
            Ok(edit.expected()),
            "{reached}"
        );
        edit.assert_visible(&world.pin());
        assert_eq!(world.list("heads"), ["00000000000000000008", "first"]);
        assert_eq!(
            world.list("generations/00000000000000000008").len(),
            1,
            "{reached}"
        );
    }
}

#[test]
fn a_killed_writer_loses_nothing_part_0() {
    kill_after_each_operation(0);
}
#[test]
fn a_killed_writer_loses_nothing_part_1() {
    kill_after_each_operation(1);
}
#[test]
fn a_killed_writer_loses_nothing_part_2() {
    kill_after_each_operation(2);
}
#[test]
fn a_killed_writer_loses_nothing_part_3() {
    kill_after_each_operation(3);
}
