//! Check the document boundary before any left-text read or learning operation.
use super::service::{compartment, range, selection, Data};
use windows::{core::*, Win32::{Foundation::{E_FAIL, E_NOTIMPL, E_UNEXPECTED, S_FALSE}, System::{Com::CoTaskMemFree, Variant::VARIANT},
    UI::{Input::KeyboardAndMouse::GetFocus, TextServices::*, WindowsAndMessaging::*}}};

fn app_allows_learning(name: Option<&str>) -> bool {
    let Some(name) = name.filter(|n| !n.is_empty()) else { return false; };
    !["1password.exe", "bitwarden.exe", "keepass.exe", "keepassxc.exe", "enpass.exe", "dashlane.exe"]
        .iter().any(|excluded| name.eq_ignore_ascii_case(excluded))
}

pub(super) fn app_allows_ascii_spacing(name: Option<&str>) -> bool {
    app_allows_learning(name) && ![
        "cmd.exe", "powershell.exe", "pwsh.exe", "conhost.exe", "openconsole.exe",
        "windowsterminal.exe", "windowsterminalpreview.exe", "mintty.exe",
        "code.exe", "code - insiders.exe", "cursor.exe", "zed.exe", "gvim.exe",
        "obsidian.exe", "idea64.exe", "clion64.exe", "pycharm64.exe", "webstorm64.exe",
        "rider64.exe", "phpstorm64.exe", "goland64.exe", "rubymine64.exe", "datagrip64.exe",
    ].iter().any(|excluded| name.is_some_and(|name| name.eq_ignore_ascii_case(excluded)))
}

impl Data {
    pub(super) fn update_privacy(&self, context: &ITfContext, cookie: u32) -> Result<()> {
        let app = std::env::current_exe().ok();
        let known_app = app.as_ref().and_then(|p| p.file_name()).and_then(|n| n.to_str());
        let previous = self.state.borrow().engine.privacy_allowed();
        let allowed = app_allows_learning(known_app) && unsafe {
            !compartment(context, &GUID_COMPARTMENT_KEYBOARD_DISABLED)
                && !compartment(context, &GUID_COMPARTMENT_EMPTYCONTEXT)
                && context.GetStatus().is_ok_and(|s| s.dwDynamicFlags & TF_SD_READONLY == 0)
                // An unavailable scope pauses learning and context, including mid-composition.
                && private_scope(context, cookie).is_ok_and(|private| !private)
        };
        let mut s = self.state.borrow_mut();
        s.engine.set_privacy_allowed(allowed).ok_or(E_FAIL)?;
        if !allowed {
            s.spacing_prev = None;
            s.snapshot.prediction_pending = false;
            self.ascii_spacing_continuation.set(false);
        }
        // The core closed its candidates with the pause; do not leave the old list on screen.
        if previous && !s.engine.privacy_allowed() && !s.snapshot.candidates.is_empty() {
            s.snapshot.candidates.clear();
            s.snapshot.selected = None;
            s.snapshot.prediction = false;
            s.snapshot.total = 0;
            s.snapshot.first = 0;
            if let Some(c) = &s.candidates { c.data.close(); }
        }
        drop(s);
        if previous && !allowed { self.watch_prediction(false, false); }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum FocusKind { Password, RichEdit, Other }

fn classify_focus(class: &str, style: u32) -> FocusKind {
    let rich_edit = class.starts_with("richedit");
    if (class == "edit" || rich_edit) && style & ES_PASSWORD as u32 != 0 {
        FocusKind::Password
    } else if rich_edit && style != 0 {
        FocusKind::RichEdit
    } else {
        FocusKind::Other
    }
}

/// Whether a failed first `GetValue` means the field has no scope. Windows 11 Notepad
/// (`RichEditD2DPT`) answers `E_FAIL` for an unlabelled field, as measured upstream (BopoMola #190);
/// any other host's failure leaves the field unknown.
fn unset_scope_failure(code: HRESULT, focus: FocusKind) -> bool {
    code == E_NOTIMPL || (code == E_FAIL && focus == FocusKind::RichEdit)
}

pub(super) unsafe fn private_scope(context: &ITfContext, cookie: u32) -> Result<bool> {
    let focus = GetFocus();
    let mut class = [0u16; 128];
    let length = GetClassNameW(focus, &mut class);
    let class = String::from_utf16_lossy(&class[..length as usize]).to_ascii_lowercase();
    let focus = classify_focus(&class, GetWindowLongW(focus, GWL_STYLE) as u32);
    if focus == FocusKind::Password { return Ok(true); }
    let selected = range(selection(context, cookie)?);
    // The projected method discards S_FALSE when there is no interface to return.
    let mut property = std::ptr::null_mut();
    let status = (Interface::vtable(context).GetAppProperty)(
        context.as_raw(), &GUID_PROP_INPUTSCOPE, &mut property,
    );
    if matches!(status, S_FALSE | E_NOTIMPL) {
        return Ok(false);
    }
    status.ok()?;
    let property: ITfReadOnlyProperty = Type::from_abi(property)?;
    let value = match property.GetValue(cookie, &selected) {
        Ok(value) => value,
        Err(error) if unset_scope_failure(error.code(), focus) => return Ok(false),
        Err(error) => return Err(error),
    };
    // VT_EMPTY across a selection can also mean that the range spans different scopes:
    // ask again at its start, and treat any failure of that second query as unknown.
    if value.is_empty() && !selected.IsEmpty(cookie)?.as_bool() {
        let start = selected.Clone()?;
        start.Collapse(cookie, TF_ANCHOR_START)?;
        return scope_value_is_private(&property.GetValue(cookie, &start)?);
    }
    scope_value_is_private(&value)
}

fn scope_value_is_private(value: &VARIANT) -> Result<bool> {
    // A successful query without a scope is normal. An unreadable scope is unknown.
    if value.is_empty() {
        return Ok(false);
    }
    let scope = IUnknown::try_from(value)?.cast::<ITfInputScope>()?;
    unsafe {
        let mut scopes = std::ptr::null_mut();
        let mut count = 0;
        scope.GetInputScopes(&mut scopes, &mut count)?;
        let private = match (count, scopes.is_null()) {
            (0, _) => Ok(false),
            (_, true) => Err(E_UNEXPECTED.into()),
            (_, false) => Ok(std::slice::from_raw_parts(scopes, count as usize).iter().any(|scope| {
                [IS_PRIVATE, IS_PASSWORD, IS_NUMERIC_PASSWORD, IS_NUMERIC_PIN,
                    IS_ALPHANUMERIC_PIN, IS_ALPHANUMERIC_PIN_SET].contains(scope)
            })),
        };
        CoTaskMemFree(Some(scopes.cast()));
        private
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn missing_scope_is_distinct_from_an_invalid_scope() {
        assert!(matches!(scope_value_is_private(&VARIANT::default()), Ok(false)));
        assert!(scope_value_is_private(&VARIANT::from(IS_DEFAULT.0)).is_err());
    }

    #[test]
    fn only_a_plain_rich_edit_reads_a_failed_scope_query_as_unset() {
        let password = ES_PASSWORD as u32;
        assert_eq!(classify_focus("richeditd2dpt", 0x5001_0004), FocusKind::RichEdit);
        assert_eq!(classify_focus("richedit50w", 0x5001_0004 | password), FocusKind::Password);
        assert_eq!(classify_focus("edit", password), FocusKind::Password);
        assert_eq!(classify_focus("edit", 0x5001_0004), FocusKind::Other);
        assert_eq!(classify_focus("richedit50w", 0), FocusKind::Other);
        assert_eq!(classify_focus("chrome_widgetwin_1", 0x5001_0004), FocusKind::Other);
        assert!(unset_scope_failure(E_FAIL, FocusKind::RichEdit));
        for focus in [FocusKind::Other, FocusKind::Password] {
            assert!(!unset_scope_failure(E_FAIL, focus));
            assert!(unset_scope_failure(E_NOTIMPL, focus));
        }
        assert!(!unset_scope_failure(E_UNEXPECTED, FocusKind::RichEdit));
    }

    #[test]
    fn command_and_password_hosts_pass_english_keys_through() {
        for name in [None, Some("WindowsTerminal.exe"), Some("pwsh.exe"), Some("Code.exe"), Some("KeePassXC.exe")] {
            assert!(!app_allows_ascii_spacing(name));
        }
        assert!(app_allows_ascii_spacing(Some("Notepad.exe")));
    }

    #[test]
    fn unknown_identity_and_windows_password_managers_pause_learning() {
        for app in [None, Some(""), Some("1Password.exe"), Some("KeePassXC.exe"), Some("bitwarden.exe")] {
            assert!(!app_allows_learning(app));
        }
        for app in ["notepad.exe", "ApplicationFrameHost.exe", "shanjie_tsf_compat.exe"] {
            assert!(app_allows_learning(Some(app)));
        }
    }
}
