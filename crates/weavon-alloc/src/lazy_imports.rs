use std::ffi::CStr;

#[cfg(weavon_lazy_imports)]
#[allow(unsafe_code, reason = "calls the check of lazy_imports.c")]
mod table {
    use std::ffi::{CStr, c_char};

    // SAFETY: `lazy_link.py` links both symbols with these types.
    unsafe extern "C" {
        safe static weavon_lazy_count: u32;
        unsafe fn weavon_lazy_missing(index: u32) -> *const c_char;
    }

    pub(super) fn lookups() -> Vec<Option<&'static CStr>> {
        (0..weavon_lazy_count)
            .map(|index| {
                // SAFETY: `index` is below the count.
                let name = unsafe { weavon_lazy_missing(index) };
                // SAFETY: A name that is not null is a C string in the
                // constants of the program.
                (!name.is_null()).then(|| unsafe { CStr::from_ptr(name) })
            })
            .collect()
    }
}

#[cfg(not(weavon_lazy_imports))]
mod table {
    pub(super) fn lookups() -> Vec<Option<&'static super::CStr>> {
        Vec::new()
    }
}

/// Looks up each function that the program finds at its first call, and gives
/// the name of each function that this macOS does not have.
pub fn lazy_imports() -> Vec<Option<&'static CStr>> {
    table::lookups()
}
