use std::collections::BTreeMap;
use std::io;

use weavon::{
    Accounts, EntryAccess, Host, PathKind, Principal, Text, UnixAccounts, UnixEntry, UnixGroup,
    WindowsAccount, WindowsAccounts, WindowsEntry, WindowsGrant,
};

use super::{Cause, Refusal, check, windows_entries};

const ALICE: u32 = 501;
const OPS: u32 = 502;
const MALLORY: u32 = 1002;
const STAFF: u32 = 20;
const ADMIN: u32 = 80;
const NOBODY: u32 = 65534;

struct FakeHost {
    accounts: Accounts,
    cwd: String,
    entries: BTreeMap<String, EntryAccess>,
    links: BTreeMap<String, String>,
    account_reads: usize,
}

impl FakeHost {
    fn unix(accounts: UnixAccounts) -> Self {
        let mut host = FakeHost {
            accounts: Accounts::Unix(accounts),
            cwd: "/home/alice".to_owned(),
            entries: BTreeMap::new(),
            links: BTreeMap::new(),
            account_reads: 0,
        };
        host.put("/", folder(0, 0, 0o755));
        host
    }

    fn put(&mut self, path: &str, entry: UnixEntry) {
        self.entries
            .insert(path.to_owned(), EntryAccess::Unix(entry));
    }

    fn link(&mut self, path: &str, target: &str) {
        self.put(
            path,
            UnixEntry {
                kind: PathKind::SymbolicLink,
                mode: 0o777,
                ..file(ALICE, ALICE, 0o777)
            },
        );
        self.links.insert(path.to_owned(), target.to_owned());
    }
}

impl Host for FakeHost {
    fn accounts(&mut self) -> io::Result<Accounts> {
        self.account_reads += 1;
        Ok(self.accounts.clone())
    }

    fn user_id(&mut self) -> io::Result<u32> {
        match &self.accounts {
            Accounts::Unix(accounts) => Ok(accounts.uid),
            _ => Err(io::ErrorKind::Unsupported.into()),
        }
    }

    fn working_directory(&mut self) -> io::Result<Text> {
        Ok(self.cwd.as_str().into())
    }

    fn read_link(&mut self, path: &str) -> io::Result<Text> {
        self.links
            .get(path)
            .map(|target| target.as_str().into())
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))
    }

    fn entry_access(&mut self, paths: &[&str]) -> io::Result<Vec<EntryAccess>> {
        paths
            .iter()
            .map(|path| {
                self.entries
                    .get(*path)
                    .cloned()
                    .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, *path))
            })
            .collect()
    }
}

fn name(id: u32) -> Text {
    match id {
        0 => "root",
        ALICE => "alice",
        OPS => "ops",
        MALLORY => "mallory",
        STAFF => "staff",
        ADMIN => "admin",
        NOBODY => "nobody",
        _ => "other",
    }
    .into()
}

fn file(uid: u32, gid: u32, mode: u32) -> UnixEntry {
    UnixEntry {
        kind: PathKind::File,
        uid,
        owner_name: name(uid),
        gid,
        group_name: name(gid),
        mode,
        ignores_owners: false,
        acl_writers: Vec::new(),
    }
}

fn folder(uid: u32, gid: u32, mode: u32) -> UnixEntry {
    UnixEntry {
        kind: PathKind::Directory,
        ..file(uid, gid, mode)
    }
}

fn alice() -> UnixAccounts {
    UnixAccounts {
        uid: ALICE,
        name: "alice".into(),
        admin_groups: vec![UnixGroup {
            gid: ADMIN,
            name: "admin".into(),
        }],
        admins: vec![0, OPS],
        private_group: Some(UnixGroup {
            gid: ALICE,
            name: "alice".into(),
        }),
        sole_account: false,
    }
}

fn tools() -> FakeHost {
    let mut host = FakeHost::unix(alice());
    host.put("/opt", folder(0, 0, 0o755));
    host.put("/opt/tools", folder(0, 0, 0o755));
    host.put("/opt/tools/run", file(ALICE, ALICE, 0o755));
    host
}

fn refusal(host: &mut FakeHost, program: &str) -> (String, Cause) {
    let Err(refusal) = check(program, host) else {
        panic!("the rule accepts {program}");
    };
    (refusal.entry, refusal.cause)
}

#[test]
fn a_program_that_only_the_user_and_root_can_change_passes() {
    let mut host = tools();
    assert_eq!(check("/opt/tools/run", &mut host), Ok(()));
    host.cwd = "/opt".to_owned();
    assert_eq!(check("tools/./run", &mut host), Ok(()));
}

#[test]
fn the_refusal_names_the_entry_the_cause_and_the_fix() {
    let mut host = FakeHost::unix(alice());
    host.put("/srv", folder(0, 0, 0o755));
    host.put("/srv/share", folder(0, STAFF, 0o775));
    host.put("/srv/share/run", file(ALICE, ALICE, 0o755));
    let Err(refusal) = check("/srv/share/run", &mut host) else {
        panic!("the rule accepts a folder that group staff can write");
    };
    assert_eq!(
        refusal.to_string(),
        "/srv/share is writable by group staff. Remove the write permission of the group, for example with 'chmod g-w', or move the program."
    );
}

#[test]
fn each_row_refuses_the_entry_that_another_person_can_change() {
    let cases: [(UnixEntry, Cause); 5] = [
        (folder(MALLORY, 0, 0o755), Cause::Owner("mallory".into())),
        (folder(0, 0, 0o757), Cause::OtherUsers),
        (folder(0, STAFF, 0o775), Cause::Group("staff".into())),
        (
            UnixEntry {
                acl_writers: vec![Principal::User("mallory".into())],
                ..folder(0, 0, 0o755)
            },
            Cause::Acl("user mallory".into()),
        ),
        (
            UnixEntry {
                ignores_owners: true,
                ..folder(ALICE, ALICE, 0o777)
            },
            Cause::IgnoredOwners,
        ),
    ];
    for (entry, cause) in cases {
        let mut host = tools();
        host.put("/opt/tools", entry);
        assert_eq!(
            refusal(&mut host, "/opt/tools/run"),
            ("/opt/tools".to_owned(), cause)
        );
    }
}

#[test]
fn a_root_without_an_owner_in_the_user_namespace_passes_only_when_nobody_else_can_write_it() {
    let mut host = tools();
    host.put("/", folder(NOBODY, NOBODY, 0o755));
    assert_eq!(check("/opt/tools/run", &mut host), Ok(()));

    for (root, cause) in [
        (folder(NOBODY, NOBODY, 0o777), Cause::OtherUsers),
        (folder(NOBODY, STAFF, 0o775), Cause::Group("staff".into())),
        (
            UnixEntry {
                acl_writers: vec![Principal::User("mallory".into())],
                ..folder(NOBODY, NOBODY, 0o755)
            },
            Cause::Acl("user mallory".into()),
        ),
    ] {
        let mut host = tools();
        host.put("/", root);
        assert_eq!(
            refusal(&mut host, "/opt/tools/run"),
            ("/".to_owned(), cause)
        );
    }

    let mut host = tools();
    host.put("/", folder(NOBODY, NOBODY, 0o755));
    host.put("/opt", folder(NOBODY, NOBODY, 0o755));
    assert_eq!(
        refusal(&mut host, "/opt/tools/run"),
        ("/opt".to_owned(), Cause::Owner("nobody".into()))
    );
}

#[test]
fn the_accounts_of_the_system_are_read_only_for_an_entry_that_the_user_and_root_cannot_prove() {
    let mut host = tools();
    assert_eq!(check("/opt/tools/run", &mut host), Ok(()));
    assert_eq!(host.account_reads, 0);
    host.put("/opt/tools", folder(OPS, ADMIN, 0o775));
    assert_eq!(check("/opt/tools/run", &mut host), Ok(()));
    assert_eq!(host.account_reads, 1);
}

#[test]
fn the_user_root_the_admins_and_the_private_group_can_change_an_entry() {
    let entries = [
        folder(OPS, ADMIN, 0o775),
        folder(ALICE, ALICE, 0o775),
        UnixEntry {
            acl_writers: vec![
                Principal::User("alice".into()),
                Principal::User("0".into()),
                Principal::Group("admin".into()),
                Principal::Group("501".into()),
            ],
            ..folder(0, 0, 0o755)
        },
        folder(0, 0, 0o1777),
    ];
    for entry in entries {
        let mut host = tools();
        host.put("/opt/tools", entry.clone());
        assert_eq!(check("/opt/tools/run", &mut host), Ok(()), "{entry:?}");
    }
}

#[test]
fn a_group_of_the_user_needs_proof_that_no_other_person_is_in_it() {
    let mut host = tools();
    host.put("/opt/tools", folder(ALICE, ALICE, 0o775));
    let Accounts::Unix(accounts) = &mut host.accounts else {
        unreachable!()
    };
    accounts.private_group = None;
    assert_eq!(
        refusal(&mut host, "/opt/tools/run"),
        ("/opt/tools".to_owned(), Cause::Group("alice".into()))
    );
}

#[test]
fn a_volume_that_ignores_owners_passes_only_on_a_mac_with_one_account() {
    let mut host = tools();
    host.put(
        "/opt/tools/run",
        UnixEntry {
            ignores_owners: true,
            ..file(ALICE, ALICE, 0o777)
        },
    );
    assert_eq!(
        refusal(&mut host, "/opt/tools/run"),
        ("/opt/tools/run".to_owned(), Cause::IgnoredOwners)
    );
    let Accounts::Unix(accounts) = &mut host.accounts else {
        unreachable!()
    };
    accounts.sole_account = true;
    assert_eq!(check("/opt/tools/run", &mut host), Ok(()));
}

#[test]
fn a_shared_folder_protects_the_entries_of_the_user_but_not_the_entries_of_others() {
    let mut host = FakeHost::unix(alice());
    host.put("/tmp", folder(0, 0, 0o1777));
    host.put("/tmp/run", file(ALICE, ALICE, 0o755));
    assert_eq!(check("/tmp/run", &mut host), Ok(()));
    host.put("/tmp/run", file(MALLORY, MALLORY, 0o755));
    assert_eq!(
        refusal(&mut host, "/tmp/run"),
        ("/tmp/run".to_owned(), Cause::Owner("mallory".into()))
    );
}

#[test]
fn the_check_follows_each_link_and_ignores_the_mode_of_a_link() {
    let mut host = tools();
    host.put("/usr", folder(0, 0, 0o755));
    host.put("/usr/bin", folder(0, 0, 0o755));
    host.link("/usr/bin/run", "../../opt/tools/run");
    assert_eq!(check("/usr/bin/run", &mut host), Ok(()));
    host.put("/opt/tools", folder(0, STAFF, 0o775));
    assert_eq!(
        refusal(&mut host, "/usr/bin/run"),
        ("/opt/tools".to_owned(), Cause::Group("staff".into()))
    );
}

#[test]
fn a_link_owned_by_another_person_fails() {
    let mut host = tools();
    host.link("/opt/run", "/opt/tools/run");
    host.put(
        "/opt/run",
        UnixEntry {
            kind: PathKind::SymbolicLink,
            ..file(MALLORY, MALLORY, 0o777)
        },
    );
    assert_eq!(
        refusal(&mut host, "/opt/run"),
        ("/opt/run".to_owned(), Cause::Owner("mallory".into()))
    );
}

#[test]
fn a_parent_part_after_a_link_goes_to_the_parent_of_the_target() {
    let mut host = tools();
    host.put("/home", folder(0, 0, 0o755));
    host.put("/home/alice", folder(ALICE, ALICE, 0o755));
    host.link("/home/alice/bin", "/opt/tools");
    host.put("/home/run", file(MALLORY, MALLORY, 0o755));
    host.put("/opt/run", file(ALICE, ALICE, 0o755));
    assert_eq!(check("bin/../run", &mut host), Ok(()));
    host.put("/opt/run", file(MALLORY, MALLORY, 0o755));
    assert_eq!(
        refusal(&mut host, "bin/../run"),
        ("/opt/run".to_owned(), Cause::Owner("mallory".into()))
    );
}

#[test]
fn a_loop_of_links_stops_the_check() {
    let mut host = tools();
    host.link("/opt/a", "/opt/b");
    host.link("/opt/b", "a");
    assert_eq!(
        refusal(&mut host, "/opt/a"),
        ("/opt/a".to_owned(), Cause::Links)
    );
}

#[test]
fn an_entry_without_facts_fails() {
    let mut host = tools();
    let Err(refusal) = check("/opt/tools/missing", &mut host) else {
        panic!("the rule accepts an entry with no facts");
    };
    assert_eq!(refusal.entry, "/opt/tools/missing");
    assert!(matches!(refusal.cause, Cause::Unknown(_)), "{refusal:?}");
}

/// A deterministic random sequence, so that a failure repeats.
struct Random(u64);

impl Random {
    fn next(&mut self, below: u32) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        u32::try_from((self.0 >> 33) % u64::from(below)).unwrap_or(0)
    }

    fn pick<T: Copy>(&mut self, items: &[T]) -> T {
        items[self.next(items.len() as u32) as usize]
    }
}

/// The model of the rule: `true` when another person can change the
/// entry. Only group admin, and group alice when mallory is not in it, have
/// members that the system can prove.
fn open_to_others(entry: &UnixEntry, mallory_in_alice: bool, sole_account: bool) -> bool {
    let open_group = |gid: u32| !(gid == ADMIN || (gid == ALICE && !mallory_in_alice));
    let in_named = |principal: &Principal| match principal {
        Principal::User(name) => name == "mallory" || name == "1002",
        Principal::Group(name) => !(name == "admin" || (name == "alice" && !mallory_in_alice)),
        _ => true,
    };
    if entry.ignores_owners {
        return !sole_account;
    }
    let sticky = entry.kind == PathKind::Directory && entry.mode & 0o1000 != 0;
    entry.uid == MALLORY
        || (!sticky && entry.mode & 0o002 != 0)
        || (!sticky && entry.mode & 0o020 != 0 && open_group(entry.gid))
        || entry.acl_writers.iter().any(in_named)
}

#[test]
fn the_rule_refuses_a_path_exactly_at_the_first_entry_that_is_open_to_another_person() {
    let owners = [0, ALICE, OPS, MALLORY];
    let groups = [0, ALICE, STAFF, ADMIN, MALLORY];
    let writers = [
        Principal::User("alice".into()),
        Principal::User("root".into()),
        Principal::User("mallory".into()),
        Principal::User("1002".into()),
        Principal::Group("staff".into()),
        Principal::Group("admin".into()),
        Principal::Group("alice".into()),
        Principal::Group("mallory".into()),
    ];
    let mut random = Random(0x5eed);
    let (mut accepted, mut refused) = (0, 0);
    for chain in 0..3000 {
        let mallory_in_alice = random.next(4) == 0;
        let sole_account = random.next(2) == 0;
        let mut accounts = alice();
        accounts.sole_account = sole_account;
        if mallory_in_alice {
            accounts.private_group = None;
        }
        let mut host = FakeHost::unix(accounts);
        let depth = 1 + random.next(4);
        let mut path = String::new();
        let mut paths = vec!["/".to_owned()];
        for level in 0..=depth {
            path.push_str(&format!("/e{level}"));
            let mode = random.next(0o2000) & 0o1777;
            let mode = if random.next(2) == 0 {
                mode & 0o1755
            } else {
                mode
            };
            let mut entry = if level == depth {
                file(random.pick(&owners), random.pick(&groups), mode)
            } else {
                folder(random.pick(&owners), random.pick(&groups), mode)
            };
            if random.next(3) == 0 {
                entry.uid = if random.next(2) == 0 { 0 } else { ALICE };
            }
            if random.next(5) == 0 {
                entry
                    .acl_writers
                    .push(writers[random.next(8) as usize].clone());
            }
            entry.ignores_owners = random.next(20) == 0;
            host.put(&path, entry);
            paths.push(path.clone());
        }
        let model = paths.iter().find(|path| {
            let EntryAccess::Unix(entry) = &host.entries[path.as_str()] else {
                unreachable!()
            };
            open_to_others(entry, mallory_in_alice, sole_account)
        });
        match (check(&path, &mut host), model) {
            (Ok(()), None) => accepted += 1,
            (Err(Refusal { entry, .. }), Some(first)) if entry == *first => refused += 1,
            (result, model) => panic!(
                "chain {chain}: the rule gives {result:?} and the model gives {model:?} for {:?}",
                host.entries
            ),
        }
    }
    assert!(accepted > 100 && refused > 100, "{accepted} {refused}");
}

fn account(sid: &str, name: &str) -> WindowsAccount {
    WindowsAccount {
        sid: sid.into(),
        name: name.into(),
    }
}

fn windows_entry(kind: PathKind, grants: &[(WindowsAccount, u32)]) -> EntryAccess {
    EntryAccess::Windows(WindowsEntry {
        kind,
        owner: account("S-1-5-32-544", r"BUILTIN\Administrators"),
        grants: grants
            .iter()
            .map(|(account, rights)| WindowsGrant {
                account: account.clone(),
                rights: *rights,
            })
            .collect(),
    })
}

const USER: &str = "S-1-5-21-1-2-3-1001";
const AUTHENTICATED: &str = "S-1-5-11";

fn windows_tools() -> FakeHost {
    let users = account(AUTHENTICATED, r"NT AUTHORITY\Authenticated Users");
    let mut host = FakeHost {
        accounts: Accounts::Windows(WindowsAccounts { user: USER.into() }),
        cwd: r"C:\Users\alice".to_owned(),
        entries: BTreeMap::new(),
        links: BTreeMap::new(),
        account_reads: 0,
    };
    host.entries.insert(
        r"C:\".to_owned(),
        windows_entry(PathKind::Directory, &[(users, 0x4 | 0x2 | 0x20)]),
    );
    host.entries.insert(
        r"C:\Tools".to_owned(),
        windows_entry(
            PathKind::Directory,
            &[(account(USER, r"PC\alice"), 0x1f_01ff)],
        ),
    );
    host.entries.insert(
        r"C:\Tools\run.exe".to_owned(),
        windows_entry(PathKind::File, &[(account("S-1-5-18", ""), 0x1f_01ff)]),
    );
    host
}

#[test]
fn a_windows_path_has_each_entry_from_the_root_of_its_drive() {
    assert_eq!(
        windows_entries(r"C:\Tools\run.exe"),
        [r"C:\", r"C:\Tools", r"C:\Tools\run.exe"]
    );
    assert_eq!(
        windows_entries(r"\\server\share\run.exe"),
        [r"\\server\share\", r"\\server\share\run.exe"]
    );
    assert!(windows_entries(r"Tools\run.exe").is_empty());
}

#[test]
fn a_windows_program_that_only_the_user_and_the_system_can_change_passes() {
    let mut host = windows_tools();
    assert_eq!(check(r"C:\Tools\run.exe", &mut host), Ok(()));
}

#[test]
fn a_windows_grant_to_another_account_fails() {
    let mut host = windows_tools();
    host.entries.insert(
        r"C:\Tools".to_owned(),
        windows_entry(
            PathKind::Directory,
            &[(
                account(AUTHENTICATED, r"NT AUTHORITY\Authenticated Users"),
                0x40,
            )],
        ),
    );
    assert_eq!(
        refusal(&mut host, r"C:\Tools\run.exe"),
        (
            r"C:\Tools".to_owned(),
            Cause::Acl(r"NT AUTHORITY\Authenticated Users".into())
        )
    );
    let mut host = windows_tools();
    host.entries.insert(
        r"C:\Tools\run.exe".to_owned(),
        windows_entry(PathKind::File, &[(account("S-1-5-21-9-9-9-1002", ""), 0x2)]),
    );
    assert_eq!(
        refusal(&mut host, r"C:\Tools\run.exe"),
        (
            r"C:\Tools\run.exe".to_owned(),
            Cause::Acl("S-1-5-21-9-9-9-1002".into())
        )
    );
}

#[test]
fn a_windows_entry_owned_by_another_account_fails() {
    let mut host = windows_tools();
    host.entries.insert(
        r"C:\Tools".to_owned(),
        EntryAccess::Windows(WindowsEntry {
            kind: PathKind::Directory,
            owner: account("S-1-5-21-9-9-9-1002", r"PC\mallory"),
            grants: Vec::new(),
        }),
    );
    assert_eq!(
        refusal(&mut host, r"C:\Tools\run.exe"),
        (r"C:\Tools".to_owned(), Cause::Owner(r"PC\mallory".into()))
    );
}

const MALLORY_SID: &str = "S-1-5-21-9-9-9-1002";

fn windows_folder_of(owner: &str) -> EntryAccess {
    EntryAccess::Windows(WindowsEntry {
        kind: PathKind::Directory,
        owner: account(owner, ""),
        grants: Vec::new(),
    })
}

#[test]
fn the_windows_check_follows_each_link_of_a_chain_and_checks_its_folder() {
    let mut host = windows_tools();
    host.entries.insert(
        r"C:\Tools\run.exe".to_owned(),
        windows_entry(PathKind::SymbolicLink, &[]),
    );
    host.links.insert(
        r"C:\Tools\run.exe".to_owned(),
        r"..\Links\step.exe".to_owned(),
    );
    host.entries
        .insert(r"C:\Links".to_owned(), windows_folder_of(USER));
    host.entries.insert(
        r"C:\Links\step.exe".to_owned(),
        windows_entry(PathKind::SymbolicLink, &[]),
    );
    host.links.insert(
        r"C:\Links\step.exe".to_owned(),
        r"\\?\D:\Real\run.exe".to_owned(),
    );
    host.entries
        .insert(r"D:\".to_owned(), windows_folder_of("S-1-5-18"));
    host.entries
        .insert(r"D:\Real".to_owned(), windows_folder_of(USER));
    host.entries.insert(
        r"D:\Real\run.exe".to_owned(),
        windows_entry(PathKind::File, &[]),
    );
    assert_eq!(check(r"C:\Tools\run.exe", &mut host), Ok(()));
    host.entries
        .insert(r"C:\Links".to_owned(), windows_folder_of(MALLORY_SID));
    assert_eq!(
        refusal(&mut host, r"C:\Tools\run.exe"),
        (r"C:\Links".to_owned(), Cause::Owner(MALLORY_SID.into()))
    );
    host.entries
        .insert(r"C:\Links".to_owned(), windows_folder_of(USER));
    host.links.remove(r"C:\Links\step.exe");
    assert!(matches!(
        refusal(&mut host, r"C:\Tools\run.exe"),
        (entry, Cause::Unknown(_)) if entry == r"C:\Links\step.exe"
    ));
}

#[test]
fn a_windows_link_that_another_account_can_write_fails() {
    let mut host = windows_tools();
    host.entries.insert(
        r"C:\Tools\run.exe".to_owned(),
        windows_entry(PathKind::SymbolicLink, &[(account(MALLORY_SID, ""), 0x2)]),
    );
    host.links.insert(
        r"C:\Tools\run.exe".to_owned(),
        r"C:\Tools\real.exe".to_owned(),
    );
    assert_eq!(
        refusal(&mut host, r"C:\Tools\run.exe"),
        (
            r"C:\Tools\run.exe".to_owned(),
            Cause::Acl(MALLORY_SID.into())
        )
    );
}

#[test]
fn another_account_that_can_add_a_file_next_to_a_windows_program_fails() {
    let users = account(AUTHENTICATED, r"NT AUTHORITY\Authenticated Users");
    for rights in [0x2, 0x4000_0000] {
        let mut host = windows_tools();
        host.entries.insert(
            r"C:\Tools".to_owned(),
            windows_entry(PathKind::Directory, &[(users.clone(), rights)]),
        );
        assert_eq!(
            refusal(&mut host, r"C:\Tools\run.exe"),
            (
                r"C:\Tools".to_owned(),
                Cause::Acl(r"NT AUTHORITY\Authenticated Users".into())
            ),
            "{rights:#x}"
        );
        host.entries.insert(
            r"C:\Tools\Sub".to_owned(),
            windows_entry(PathKind::Directory, &[(account(USER, ""), 0x1f_01ff)]),
        );
        host.entries.insert(
            r"C:\Tools\Sub\run.exe".to_owned(),
            windows_entry(PathKind::File, &[]),
        );
        assert_eq!(check(r"C:\Tools\Sub\run.exe", &mut host), Ok(()));
    }
}
