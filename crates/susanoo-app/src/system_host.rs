//! What the engine asks the platform about itself (the old host ABI).
//!
//! The engine's `src/system/systemImpl.cpp` answered four questions in C++:
//! the locale, the user's name, the CPU and RAM counts, and the battery. They
//! are here now, on std and the Linux interfaces the engine read itself
//! (`/sys/class/power_supply`).

use std::ffi::{CString, c_char, c_int, c_void};

/// A string handed to the engine, freed through [`free_string`].
fn into_c(text: String) -> *mut c_char {
    CString::new(text)
        .map(CString::into_raw)
        .unwrap_or(std::ptr::null_mut())
}

/// # Safety
/// `text` comes from [`into_c`] and is freed once.
unsafe extern "C" fn free_string(_user: *mut c_void, text: *mut c_char) {
    if !text.is_null() {
        // SAFETY: the caller promises a string from into_c.
        drop(unsafe { CString::from_raw(text) });
    }
}

/// The locale's name without its codeset, as `std::locale("")` gave it after
/// the engine dropped everything from the first '.': `pl_PL.UTF-8` is `pl_PL`.
/// `LC_ALL` wins over `LC_MESSAGES`, which wins over `LANG`; `C` and `POSIX`
/// mean "no locale".
fn language_tag() -> String {
    for name in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        let Ok(value) = std::env::var(name) else {
            continue;
        };
        if value.is_empty() {
            continue;
        }
        let bare = value.split('.').next().unwrap_or("").to_string();
        if bare == "C" || bare == "POSIX" {
            return String::new();
        }
        return bare;
    }
    String::new()
}

unsafe extern "C" fn language(_user: *mut c_void) -> *mut c_char {
    into_c(language_tag())
}

/// `$USER` (then `$LOGNAME`), as the engine's `getenv("USER")` did.
unsafe extern "C" fn user_name(_user: *mut c_void) -> *mut c_char {
    for name in ["USER", "LOGNAME"] {
        if let Ok(value) = std::env::var(name)
            && !value.is_empty()
        {
            return into_c(value);
        }
    }
    into_c(String::new())
}

unsafe extern "C" fn cpu_count(_user: *mut c_void) -> c_int {
    std::thread::available_parallelism()
        .map(|count| c_int::try_from(count.get()).unwrap_or(c_int::MAX))
        .unwrap_or(1)
}

unsafe extern "C" fn ram_megabytes(_user: *mut c_void) -> c_int {
    sysconf_megabytes().unwrap_or_default()
}

/// A WASI guest's memory is its linear memory: the host decides it, and the
/// game sees no physical figure.
#[cfg(target_os = "wasi")]
fn sysconf_megabytes() -> Option<c_int> {
    None
}

/// Physical memory in megabytes from `sysconf`, as the engine computed it.
#[cfg(not(target_os = "wasi"))]
fn sysconf_megabytes() -> Option<c_int> {
    // SAFETY: sysconf only reads the process's limits; both names are always
    // defined on the platforms the engine builds for.
    let pages = unsafe { libc_sysconf(SC_PHYS_PAGES) };
    // SAFETY: as above.
    let page_size = unsafe { libc_sysconf(SC_PAGESIZE) };
    if pages <= 0 || page_size <= 0 {
        return None;
    }
    let bytes = pages.checked_mul(page_size)?;
    c_int::try_from(bytes / (1024 * 1024)).ok()
}

/// `_SC_PHYS_PAGES` and `_SC_PAGESIZE` are the same values on every platform
/// the engine builds for; spelled out so no libc crate is needed.
#[cfg(not(target_os = "wasi"))]
const SC_PAGESIZE: c_int = 30;
#[cfg(not(target_os = "wasi"))]
const SC_PHYS_PAGES: c_int = 85;

#[cfg(not(target_os = "wasi"))]
unsafe extern "C" {
    #[link_name = "sysconf"]
    fn libc_sysconf(name: c_int) -> i64;
}

/// The first line of a sysfs attribute, without trailing blanks.
fn attribute(path: &std::path::Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let trimmed = text.trim_end_matches(['\n', '\r', ' ', '\t']);
    Some(trimmed.to_string())
}

fn number(path: &std::path::Path) -> Option<i64> {
    attribute(path)?.trim().parse().ok()
}

unsafe extern "C" fn power(
    _user: *mut c_void,
    discharging: *mut c_int,
    percent: *mut c_int,
    seconds: *mut c_int,
) {
    let (now_discharging, now_percent, now_seconds) = power_state();
    // SAFETY: the caller passes three writable ints (or nulls).
    unsafe {
        if !discharging.is_null() {
            *discharging = now_discharging;
        }
        if !percent.is_null() {
            *percent = now_percent;
        }
        if !seconds.is_null() {
            *seconds = now_seconds;
        }
    }
}

/// Reads `/sys/class/power_supply`: a battery's charge from `capacity`, and
/// the time left from `energy_now / power_now` (or `charge_now /
/// current_now`), in micro units either way, so the ratio needs no scaling.
fn power_state() -> (c_int, c_int, c_int) {
    let (mut percent, mut seconds) = (-1, -1);
    let mut discharging = false;

    let Ok(entries) = std::fs::read_dir("/sys/class/power_supply") else {
        return (0, -1, -1);
    };
    for entry in entries.flatten() {
        let base = entry.path();
        if attribute(&base.join("type")).as_deref() != Some("Battery") {
            continue;
        }
        if attribute(&base.join("present")).as_deref() == Some("0") {
            continue;
        }
        if percent < 0
            && let Some(capacity) = number(&base.join("capacity"))
        {
            percent = c_int::try_from(capacity.clamp(0, 100)).unwrap_or(0);
        }
        if attribute(&base.join("status")).as_deref() != Some("Discharging") {
            continue;
        }
        discharging = true;
        if seconds >= 0 {
            continue;
        }
        let now = number(&base.join("energy_now")).or_else(|| number(&base.join("charge_now")));
        let rate = number(&base.join("power_now")).or_else(|| number(&base.join("current_now")));
        if let (Some(now), Some(rate)) = (now, rate)
            && rate > 0
            && now >= 0
        {
            seconds = c_int::try_from((now as i128 * 3600 / rate as i128) as i64).unwrap_or(-1);
        }
    }

    (c_int::from(discharging), percent, seconds)
}

/// The engine's view of this table.
pub const HOST_SYSTEM: HostSystem = HostSystem {
    language,
    user_name,
    cpu_count,
    ram_megabytes,
    power,
    free_string,
    user: std::ptr::null_mut(),
};

/* The same answers, for the engine's own Rust callers (`ruby_host.rs`'s Ruby
 * `System` module, which was the engine's C++ `binding/ruby-bootstrap.cpp`).
 * The two strings are the engine's `char *` results: an allocated C string the
 * caller releases with `free_string`. */

/// `getSystemLanguage`: the locale's name without its codeset, owned.
pub(crate) fn language_now() -> *mut c_char {
    // SAFETY: the entry takes no pointer beyond the unused user word.
    unsafe { language(std::ptr::null_mut()) }
}

/// `getUserName`: `$USER`, owned.
pub(crate) fn user_name_now() -> *mut c_char {
    // SAFETY: as above.
    unsafe { user_name(std::ptr::null_mut()) }
}

/// `getCPUCount`.
pub(crate) fn cpu_count_now() -> c_int {
    // SAFETY: as above.
    unsafe { cpu_count(std::ptr::null_mut()) }
}

/// `getSystemRAM`, in megabytes.
pub(crate) fn ram_now() -> c_int {
    // SAFETY: as above.
    unsafe { ram_megabytes(std::ptr::null_mut()) }
}

/// `getPowerInfo`, as `(discharging, percent, seconds)` with -1 for unknown.
pub(crate) fn power_now() -> (bool, c_int, c_int) {
    let (mut discharging, mut percent, mut seconds) = (0, -1, -1);
    // SAFETY: three writable ints.
    unsafe {
        power(
            std::ptr::null_mut(),
            &mut discharging,
            &mut percent,
            &mut seconds,
        )
    };
    (discharging != 0, percent, seconds)
}

pub use abi::HostSystem;

mod abi {
    use std::ffi::{c_char, c_int, c_void};

    /// The C layout of `MkxpzHostSystem` in the old host ABI.
    #[repr(C)]
    pub struct HostSystem {
        pub language: unsafe extern "C" fn(*mut c_void) -> *mut c_char,
        pub user_name: unsafe extern "C" fn(*mut c_void) -> *mut c_char,
        pub cpu_count: unsafe extern "C" fn(*mut c_void) -> c_int,
        pub ram_megabytes: unsafe extern "C" fn(*mut c_void) -> c_int,
        pub power: unsafe extern "C" fn(*mut c_void, *mut c_int, *mut c_int, *mut c_int),
        pub free_string: unsafe extern "C" fn(*mut c_void, *mut c_char),
        pub user: *mut c_void,
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::CStr;

    use super::*;

    fn taken(raw: *mut c_char) -> String {
        assert!(!raw.is_null());
        // SAFETY: the value comes from into_c and is freed once here.
        unsafe { CStr::from_ptr(raw) }.to_str().unwrap().to_string()
    }

    #[test]
    fn the_language_loses_its_codeset() {
        // The environment is process-wide; restore what was there.
        let saved: Vec<Option<String>> = ["LC_ALL", "LC_MESSAGES", "LANG"]
            .iter()
            .map(|name| std::env::var(name).ok())
            .collect();

        // SAFETY: the test owns the environment for its duration.
        unsafe {
            std::env::set_var("LC_ALL", "pl_PL.UTF-8");
            assert_eq!(language_tag(), "pl_PL");
            std::env::set_var("LC_ALL", "C");
            assert_eq!(language_tag(), "");
            std::env::remove_var("LC_ALL");
            std::env::set_var("LC_MESSAGES", "de_DE.utf8");
            assert_eq!(language_tag(), "de_DE");
        }

        for (name, value) in ["LC_ALL", "LC_MESSAGES", "LANG"].iter().zip(saved) {
            match value {
                // SAFETY: as above.
                Some(value) => unsafe { std::env::set_var(name, value) },
                // SAFETY: as above.
                None => unsafe { std::env::remove_var(name) },
            }
        }
    }

    #[test]
    fn a_string_is_handed_over_and_freed() {
        // SAFETY: no arguments beyond the user pointer.
        let text = unsafe { language(std::ptr::null_mut()) };
        let copy = taken(text);
        // SAFETY: the string is freed once, here.
        unsafe { free_string(std::ptr::null_mut(), text) };
        assert!(copy.is_empty() || !copy.contains('.'));
    }

    #[test]
    fn there_is_always_at_least_one_processor() {
        // SAFETY: no arguments beyond the user pointer.
        let count = unsafe { cpu_count(std::ptr::null_mut()) };
        assert!(count >= 1, "{count}");
    }

    #[test]
    fn memory_is_reported_or_unknown() {
        // SAFETY: no arguments beyond the user pointer.
        let megabytes = unsafe { ram_megabytes(std::ptr::null_mut()) };
        assert!(megabytes >= 0);
    }

    #[test]
    fn a_machine_without_a_battery_says_so() {
        if std::fs::read_dir("/sys/class/power_supply").is_err() {
            let (discharging, percent, seconds) = power_state();
            assert_eq!((discharging, percent, seconds), (0, -1, -1));
        }
        // SAFETY: three writable ints.
        let (mut discharging, mut percent, mut seconds) = (9, 9, 9);
        unsafe {
            power(
                std::ptr::null_mut(),
                &mut discharging,
                &mut percent,
                &mut seconds,
            )
        };
        assert!((0..=1).contains(&discharging));
        assert!(percent == -1 || (0..=100).contains(&percent));
        assert!(seconds == -1 || seconds >= 0);
    }
}
