use std::sync::{Arc, Mutex, MutexGuard};
use weavon_base::Fuel;
use weavon_change_set::*;

/// One disk behind several handles. It has no writer lock, so each concurrency
/// test on it also shows that the pointer link alone is sufficient.
pub struct Shared<T>(pub Arc<Mutex<T>>);
impl<T> Shared<T> {
    fn get(&self) -> MutexGuard<'_, T> {
        self.0.lock().unwrap()
    }
}
impl<T: Disk> Disk for Shared<T> {
    fn read(&mut self, path: &str, f: &mut Fuel) -> R<Option<Found>> {
        self.get().read(path, f)
    }
    fn list(&mut self, path: &str, limit: usize, f: &mut Fuel) -> R<V<String>> {
        self.get().list(path, limit, f)
    }
    fn create(&mut self, path: &str, bytes: &[u8], f: &mut Fuel) -> R<bool> {
        self.get().create(path, bytes, f)
    }
    fn make_dir(&mut self, path: &str, f: &mut Fuel) -> R<bool> {
        self.get().make_dir(path, f)
    }
    fn flush(&mut self, path: &str) -> R<()> {
        self.get().flush(path)
    }
    fn link(&mut self, from: &str, to: &str, f: &mut Fuel) -> R<bool> {
        self.get().link(from, to, f)
    }
    fn rename(&mut self, from: &str, to: &str, f: &mut Fuel) -> R<()> {
        self.get().rename(from, to, f)
    }
    fn lock(&mut self) -> R<()> {
        Ok(())
    }
    fn unlock(&mut self) {}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum When {
    Before,
    After,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    Go,
    /// Report a disk error. Before the operation, it does not happen. After
    /// it, the effect stays.
    Fail,
    /// Report success without the operation. Only for `flush`.
    Skip,
}

pub type Step = Box<dyn FnMut(When, &str) -> Act + Send>;

pub struct Probe {
    pub inner: Box<dyn Disk + Send>,
    pub step: Step,
}

impl Probe {
    fn run<X>(&mut self, label: &str, work: impl FnOnce(&mut dyn Disk) -> R<X>) -> R<X> {
        if (self.step)(When::Before, label) == Act::Fail {
            return Err(Error::Io);
        }
        let result = work(&mut *self.inner);
        if (self.step)(When::After, label) == Act::Fail {
            return Err(Error::Io);
        }
        result
    }
}

/// A path without its digests.
fn short(path: &str) -> String {
    let part = |part: &str| match part.split_once('.') {
        Some((hex, slot)) if hex.len() == 64 => format!("candidate.{slot}"),
        _ if part.len() == 64 => "binding".into(),
        _ if part.len() == 20 && part.bytes().all(|b| b.is_ascii_digit()) => {
            part.trim_start_matches('0').to_owned()
        }
        _ => part.to_owned(),
    };
    path.split('/').map(part).collect::<Vec<_>>().join("/")
}

impl Disk for Probe {
    fn read(&mut self, path: &str, f: &mut Fuel) -> R<Option<Found>> {
        self.run(&format!("read {}", short(path)), |d| d.read(path, f))
    }
    fn list(&mut self, path: &str, limit: usize, f: &mut Fuel) -> R<V<String>> {
        self.run(&format!("list {}", short(path)), |d| d.list(path, limit, f))
    }
    fn create(&mut self, path: &str, bytes: &[u8], f: &mut Fuel) -> R<bool> {
        self.run(&format!("create {}", short(path)), |d| {
            d.create(path, bytes, f)
        })
    }
    fn make_dir(&mut self, path: &str, f: &mut Fuel) -> R<bool> {
        self.run(&format!("make_dir {}", short(path)), |d| {
            d.make_dir(path, f)
        })
    }
    fn flush(&mut self, path: &str) -> R<()> {
        let label = format!("flush {}", short(path));
        match (self.step)(When::Before, &label) {
            Act::Fail => return Err(Error::Io),
            Act::Skip => return Ok(()),
            Act::Go => {}
        }
        let result = self.inner.flush(path);
        match (self.step)(When::After, &label) {
            Act::Fail => Err(Error::Io),
            _ => result,
        }
    }
    fn link(&mut self, from: &str, to: &str, f: &mut Fuel) -> R<bool> {
        self.run(&format!("link {}", short(to)), |d| d.link(from, to, f))
    }
    fn rename(&mut self, from: &str, to: &str, f: &mut Fuel) -> R<()> {
        self.run(&format!("rename {}", short(from)), |d| {
            d.rename(from, to, f)
        })
    }
    fn lock(&mut self) -> R<()> {
        self.run("lock", |d| d.lock())
    }
    fn unlock(&mut self) {
        self.run("unlock", |d| {
            d.unlock();
            Ok(())
        })
        .ok();
    }
}
