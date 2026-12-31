use super::{Event, Kind, Status};
use std::io;

pub(crate) fn welcome() {}
pub(crate) fn reset_modes() {}
pub(crate) fn draws_stages() -> bool {
    false
}
pub(crate) fn relay_stage(_: &str, _: Option<&str>) {}

pub(super) fn write_above(
    bytes: &[u8],
    _: bool,
    write: impl FnOnce(&[u8]) -> io::Result<()>,
) -> io::Result<()> {
    write(bytes)
}

pub(crate) enum Progress {}

impl Drop for Progress {
    fn drop(&mut self) {}
}

impl Progress {
    pub(crate) fn start(_: Kind, _: Status) -> Option<Self> {
        None
    }

    pub(crate) fn update(&self, _: impl FnOnce(&mut Status)) {}
    pub(crate) fn begin(&self, _: impl FnOnce(&mut Status)) {}
    pub(crate) fn step(&self, _: bool) {}
    pub(crate) fn react(&self, _: Event) {}
    pub(crate) fn finish(self, _: bool) {}
}
