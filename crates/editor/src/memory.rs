//! Memory modes (Step 15d-2, owner's answers of 1 Dec 2026): one setting for
//! the whole app, from old computers to big ones.
//!
//! - Light: as little memory as possible (old computers, 512 MB and less):
//!   one screen-size copy per picture on screen, the window drawn without
//!   the graphics card, the font list in plain text.
//! - Balanced: the usual (picture copies up to 512 MB; 1.5 GB until 23 Dec
//!   2026: a photo comes back from the disk in a moment).
//! - Fast: picture copies kept as long as the computer has memory free.
//!
//! Automatic (no choice made): Light under 2 GB of memory, else Balanced.
//! Every mode can be chosen by hand on any computer.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MemoryMode {
    Light,
    Balanced,
    Fast,
}

/// Below this much memory the automatic choice is Light.
pub const LIGHT_BELOW: u64 = 2 << 30;

/// The mode to use: the user's choice, else the automatic one.
pub fn effective(choice: Option<MemoryMode>) -> MemoryMode {
    choice.unwrap_or_else(automatic)
}

/// The automatic choice for this computer.
pub fn automatic() -> MemoryMode {
    match total_memory() {
        Some(total) if total < LIGHT_BELOW => MemoryMode::Light,
        _ => MemoryMode::Balanced,
    }
}

/// The computer's memory in bytes.
#[cfg(unix)]
pub fn total_memory() -> Option<u64> {
    // SAFETY: sysconf only reads system values.
    let (pages, size) = unsafe { (libc::sysconf(libc::_SC_PHYS_PAGES), libc::sysconf(libc::_SC_PAGESIZE)) };
    (pages > 0 && size > 0).then(|| pages as u64 * size as u64)
}

#[cfg(windows)]
pub fn total_memory() -> Option<u64> {
    status().map(|s| s.ullTotalPhys)
}

#[cfg(not(any(unix, windows)))]
pub fn total_memory() -> Option<u64> {
    None
}

/// The memory free for programs right now, in bytes (None where the system
/// does not tell; then Fast keeps half the computer's memory at most).
pub fn available_memory() -> Option<u64> {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        // MemAvailable: what programs can still get without the system swapping.
        let text = std::fs::read_to_string("/proc/meminfo").ok()?;
        let line = text.lines().find(|l| l.starts_with("MemAvailable:"))?;
        let kb: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
        Some(kb * 1024)
    }
    #[cfg(target_os = "freebsd")]
    {
        // SAFETY: sysconf only reads system values.
        let (pages, size) = unsafe { (libc::sysconf(libc::_SC_AVPHYS_PAGES), libc::sysconf(libc::_SC_PAGESIZE)) };
        (pages > 0 && size > 0).then(|| pages as u64 * size as u64)
    }
    #[cfg(windows)]
    {
        status().map(|s| s.ullAvailPhys)
    }
    #[cfg(not(any(target_os = "linux", target_os = "android", target_os = "freebsd", windows)))]
    {
        total_memory().map(|t| t / 2)
    }
}

#[cfg(windows)]
fn status() -> Option<windows_sys::Win32::System::SystemInformation::MEMORYSTATUSEX> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY: a plain structure filled in by the system.
    let mut s: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    s.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    (unsafe { GlobalMemoryStatusEx(&mut s) } != 0).then_some(s)
}

/// How many bytes of picture copies to keep for drawing in a mode (Fast:
/// what is kept now plus what is free, leaving 1 GB for everything else).
pub fn picture_budget(mode: MemoryMode, kept_now: u64) -> u64 {
    match mode {
        MemoryMode::Light => 48 << 20,
        MemoryMode::Balanced => 512 << 20,
        MemoryMode::Fast => {
            let free = available_memory().unwrap_or(0);
            (kept_now + free).saturating_sub(1 << 30).max(1536 << 20)
        }
    }
}

/// The folder for the app's own short-lived files (~/.cache/designapp): on
/// the disk, unlike /tmp on many computers.
pub fn scratch_folder() -> Option<std::path::PathBuf> {
    use std::path::PathBuf;
    let cache = std::env::var_os("XDG_CACHE_HOME")
        .or_else(|| std::env::var_os("LOCALAPPDATA"))
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))?;
    Some(cache.join("designapp"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_computer_reports_its_memory() {
        let total = total_memory().unwrap();
        assert!(total > 64 << 20);
        let free = available_memory().unwrap();
        assert!(free > 0 && free <= total);
        assert_eq!(effective(Some(MemoryMode::Light)), MemoryMode::Light);
        assert!(picture_budget(MemoryMode::Light, 0) < picture_budget(MemoryMode::Balanced, 0));
    }
}
