//! The font every Shanjie surface uses: the family chosen in `[appearance] font_family` when it is installed, then
//! Noto Sans when it is installed, otherwise Windows' Traditional Chinese UI font.

use std::{
    ffi::CString,
    sync::{OnceLock, RwLock},
};
use windows::{
    core::{BOOL, HSTRING},
    Win32::Graphics::DirectWrite::*,
};

/// Noto Sans families in order of preference: Traditional Chinese first, then the Latin-only family (DirectWrite and
/// WinUI fall back to the system font for Han characters).
const PREFERRED: [&str; 5] = ["Noto Sans TC", "Noto Sans CJK TC", "Noto Sans HK", "Noto Sans CJK HK", "Noto Sans"];
const FALLBACK: &str = "Microsoft JhengHei UI";

/// The family the user chose, already checked to be installed. `None` keeps the automatic choice.
static CHOSEN: RwLock<Option<String>> = RwLock::new(None);

fn system_fonts() -> Option<IDWriteFontCollection> {
    unsafe {
        let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok()?;
        let mut fonts = None;
        factory.GetSystemFontCollection(&mut fonts, false).ok()?;
        fonts
    }
}

fn contains(fonts: &IDWriteFontCollection, name: &str) -> bool {
    let (mut index, mut exists) = (0, BOOL(0));
    unsafe { fonts.FindFamilyName(&HSTRING::from(name), &mut index, &mut exists).is_ok() && exists.as_bool() }
}

/// Whether a family of this name (in any of its localized names) is installed.
pub fn installed(name: &str) -> bool {
    !name.trim().is_empty() && system_fonts().is_some_and(|fonts| contains(&fonts, name.trim()))
}

/// The installed Noto Sans family, if any. Looked up once per process.
pub fn noto() -> Option<&'static str> {
    static FOUND: OnceLock<Option<&'static str>> = OnceLock::new();
    *FOUND.get_or_init(|| {
        let fonts = system_fonts()?;
        PREFERRED.into_iter().find(|name| contains(&fonts, name))
    })
}

/// Applies the profile's `font_family`: an installed family takes over every surface, anything else (empty, or a
/// font that was uninstalled) returns to the automatic choice.
pub fn choose(name: &str) {
    let name = name.trim();
    let chosen = installed(name).then(|| name.to_owned());
    if let Ok(mut current) = CHOSEN.write() {
        *current = chosen;
    }
}

fn chosen() -> Option<String> {
    CHOSEN.read().ok().and_then(|c| c.clone())
}

/// The family for Chinese text.
pub fn family() -> HSTRING {
    chosen().map_or_else(|| HSTRING::from(noto().unwrap_or(FALLBACK)), |name| HSTRING::from(name))
}

/// The family for digits and Latin labels.
pub fn label_family() -> HSTRING {
    chosen().map_or_else(|| HSTRING::from(noto().unwrap_or("Segoe UI")), |name| HSTRING::from(name))
}

fn localized(names: &IDWriteLocalizedStrings) -> Option<String> {
    unsafe {
        let mut index = 0;
        let mut exists = BOOL(0);
        let found = ["zh-tw", "zh-hk", "en-us"].into_iter().find_map(|locale| {
            (names.FindLocaleName(&HSTRING::from(locale), &mut index, &mut exists).is_ok() && exists.as_bool())
                .then_some(index)
        });
        let index = found.unwrap_or(0);
        let length = names.GetStringLength(index).ok()? as usize;
        let mut buffer = vec![0u16; length + 1];
        names.GetString(index, &mut buffer).ok()?;
        Some(String::from_utf16_lossy(&buffer[..length]))
    }
}

/// Installed font families, sorted and without duplicates, each named as Traditional Chinese users see it.
pub fn families() -> Vec<String> {
    let Some(fonts) = system_fonts() else { return Vec::new() };
    let mut names: Vec<String> = (0..unsafe { fonts.GetFontFamilyCount() })
        .filter_map(|i| unsafe { fonts.GetFontFamily(i).ok()?.GetFamilyNames().ok() })
        .filter_map(|names| localized(&names))
        // Vertical-writing variants ("@" prefix) are not usable as a horizontal UI family.
        .filter(|name| !name.is_empty() && !name.starts_with('@'))
        .collect();
    names.sort_by_key(|name| name.to_lowercase());
    names.dedup();
    names
}

/// The Noto Sans family for Shanjie.UI's WinUI windows (UTF-8), or null to keep the system default.
#[no_mangle]
pub extern "C" fn sj_ui_font() -> *const std::ffi::c_char {
    static NAME: OnceLock<Option<CString>> = OnceLock::new();
    NAME.get_or_init(|| noto().and_then(|n| CString::new(n).ok()))
        .as_ref()
        .map_or(std::ptr::null(), |n| n.as_ptr())
}

/// Installed font families for the settings picker, one per line (UTF-8). Free with `sj_string_free`.
#[no_mangle]
pub extern "C" fn sj_font_families() -> *mut std::ffi::c_char {
    let list = families().into_iter().filter(|n| !n.contains(['\n', '\0'])).collect::<Vec<_>>().join("\n");
    CString::new(list).unwrap_or_default().into_raw()
}

#[cfg(test)]
mod tests {
    use super::*;

    // CHOSEN is process-wide, so the selection cases run in one test.
    #[test]
    fn chosen_family_overrides_only_when_installed() {
        let automatic = family().to_string();
        assert!(automatic.starts_with("Noto Sans") || automatic == FALLBACK);
        choose("No Such Font Family 9f3c");
        assert_eq!(family().to_string(), automatic, "a missing font keeps the automatic family");
        choose("Segoe UI");
        assert_eq!(family().to_string(), "Segoe UI");
        assert_eq!(label_family().to_string(), "Segoe UI");
        choose("  ");
        assert_eq!(family().to_string(), automatic, "an empty choice returns to the automatic family");
    }

    #[test]
    fn families_are_sorted_unique_and_horizontal() {
        let list = families();
        assert!(list.iter().any(|n| n == "Segoe UI"));
        assert!(list.iter().all(|n| !n.starts_with('@') && !n.is_empty()));
        let mut sorted = list.clone();
        sorted.sort_by_key(|n| n.to_lowercase());
        sorted.dedup();
        assert_eq!(list, sorted);
        assert!(installed("Segoe UI") && !installed("") && !installed("No Such Font Family 9f3c"));
    }
}
