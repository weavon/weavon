use std::cell::OnceCell;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use mlua::{Function, Lua, LuaOptions, StdLib, Value};

use crate::peek::LuaText;
use crate::push;

thread_local! {
    static OS: OnceCell<Option<(Lua, Function, Function)>> = const { OnceCell::new() };
}

fn with_os<T>(call: impl FnOnce(&Lua, &Function, &Function) -> Option<T>) -> Option<T> {
    OS.with(|cell| {
        let (lua, clock, setlocale) = cell
            .get_or_init(|| {
                let lua = Lua::new_with(StdLib::OS, LuaOptions::default()).ok()?;
                let os = push::get_table(&lua.globals(), "os").ok()?;
                let clock = push::get_function(&os, "clock").ok()?;
                let setlocale = push::get_function(&os, "setlocale").ok()?;
                Some((lua, clock, setlocale))
            })
            .as_ref()?;
        call(lua, clock, setlocale)
    })
}

/// As in setlocale(3), `None` reads the locale, and the empty name takes the
/// locale of the environment.
pub(crate) fn setlocale(name: Option<&str>, category: &str) -> Option<String> {
    // setlocale(3) returns a buffer that the next call can change.
    static LOCALE: Mutex<()> = Mutex::new(());
    let _lock = LOCALE.lock().unwrap_or_else(PoisonError::into_inner);
    with_os(|lua, _, setlocale| {
        let name = name.map_or(Ok(Value::Nil), |name| push::text(lua, name));
        let arguments = vec![name.ok()?, push::text(lua, category).ok()?];
        match push::call(setlocale, arguments).ok()? {
            Value::String(name) => Some(name.text().into_string()),
            _ => None,
        }
    })
}

pub(crate) fn processor_time() -> Option<Duration> {
    with_os(|_, clock, _| {
        let seconds = match push::call(clock, Vec::new()).ok()? {
            Value::Number(n) => n,
            Value::Integer(n) => n as f64,
            _ => return None,
        };
        Duration::try_from_secs_f64(seconds).ok()
    })
}

/// Pandoc gives `getCPUTime` in picoseconds.
pub(crate) fn picoseconds(host: &mut dyn weavon_core::Host) -> std::io::Result<i64> {
    let time = match host.processor_time() {
        Ok(time) => time,
        Err(error) => processor_time().ok_or(error)?,
    };
    let picoseconds = i64::try_from(time.as_nanos().saturating_mul(1000)).unwrap_or(i64::MAX);
    Ok(picoseconds.max(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_c_clock_gives_a_time_that_does_not_decrease() {
        let first = processor_time().unwrap_or_default();
        let mut spin = 0u64;
        for index in 0..3_000_000u64 {
            spin = spin.wrapping_mul(31).wrapping_add(index);
        }
        std::hint::black_box(spin);
        let second = processor_time().unwrap_or_default();
        assert!(second >= first);
        assert!(second > Duration::ZERO);
        let mut pure = weavon_core::PureHost::default();
        assert!(picoseconds(&mut pure).unwrap_or_default() > 0);
    }
}
