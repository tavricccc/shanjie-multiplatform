//! Names the product shows and installs under. Builds before the rename installed as 善解注音
//! under `Shanjie`; the `LEGACY_*` names only find and retire that install. Internal identifiers
//! (pipe, mutex, window class and message names, SHANJIE_* variables, the upstream C ABI) keep
//! the original spelling on purpose, so old and new builds still find each other during an update.
pub const NAME: &str = "輕羽注音";
/// The folder under Program Files and under the user's local app data.
pub const FOLDER: &str = "Featherkey";
pub const LEGACY_FOLDER: &str = "Shanjie";
pub const DLL: &str = "Featherkey.dll";
pub const LEGACY_DLL: &str = "Shanjie.dll";
pub const CORE: &str = "featherkey-core.exe";
pub const LEGACY_CORE: &str = "shanjie-core.exe";

/// The input method DLL under either name: a host may still hold one from before the rename.
pub fn is_dll(name: &std::ffi::OsStr) -> bool {
    [DLL, LEGACY_DLL].iter().any(|dll| name.eq_ignore_ascii_case(dll))
}
/// The resident core under either name, for stopping one an earlier version left running.
pub fn is_core(name: &std::ffi::OsStr) -> bool {
    [CORE, LEGACY_CORE].iter().any(|core| name.eq_ignore_ascii_case(core))
}
