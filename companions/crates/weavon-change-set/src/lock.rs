use std::{
    fs::{self, File, OpenOptions},
    io::{self, ErrorKind, Read as _, Write as _},
    path::Path,
    thread,
    time::{Duration, Instant},
    vec::Vec,
};

const LONGEST_NAP: Duration = Duration::from_millis(5);
/// More bytes than any token has.
const TOKEN: u64 = 128;

/// Take the lock file, or wait for its owner.
///
/// A crashed owner leaves the file behind. When one owner keeps the file for a
/// whole `lease`, the waiter removes it. A slow owner can lose the lock in this
/// way, and the exclusive pointer link still permits only one winner.
pub(crate) fn acquire(path: &Path, token: &str, lease: Duration) -> io::Result<()> {
    let mut rival: Option<(Vec<u8>, Instant)> = None;
    let mut nap = Duration::from_micros(50);
    loop {
        match OpenOptions::new().write(true).create_new(true).open(path) {
            Ok(mut file) => return file.write_all(token.as_bytes()),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
        let owner = owner(path)?;
        rival = match (owner, rival) {
            (Some(owner), Some((last, since))) if owner == last && since.elapsed() >= lease => {
                gone(fs::remove_file(path))?;
                None
            }
            (Some(owner), Some((last, since))) if owner == last => Some((last, since)),
            (owner, _) => owner.map(|x| (x, Instant::now())),
        };
        thread::sleep(nap);
        nap = (nap * 2).min(LONGEST_NAP);
    }
}

/// Remove the lock file if this owner still has it.
pub(crate) fn release(path: &Path, token: &str) -> io::Result<()> {
    if owner(path)?.is_some_and(|owner| owner == token.as_bytes()) {
        gone(fs::remove_file(path))?;
    }
    Ok(())
}

/// The start of the lock file. Another program can leave a file of any size.
fn owner(path: &Path) -> io::Result<Option<Vec<u8>>> {
    let start = File::open(path).and_then(|file| {
        let mut start = Vec::new();
        file.take(TOKEN).read_to_end(&mut start)?;
        Ok(start)
    });
    gone(start)
}

fn gone<T>(result: io::Result<T>) -> io::Result<Option<T>> {
    match result {
        Ok(x) => Ok(Some(x)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}
