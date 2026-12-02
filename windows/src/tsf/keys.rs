use super::service::{compartment, output, pick_associated, range, selection, Data, ModeSwitch, Service_Impl, State};
use crate::{
    engine::Snapshot,
    input::{self, Special},
};
use shanjie_core::ffi::ShanjieKey;
use std::rc::Rc;
use windows::{
    core::*,
    Win32::{
        Foundation::*,
        UI::{Input::KeyboardAndMouse::*, TextServices::*},
    },
};
pub fn shift(vk: WPARAM) -> bool {
    [16, 160, 161].contains(&vk.0)
}
/// Keypad characters are literal, except 1–9 and 0 when selecting an open candidate.
pub fn numpad_literal(vk: WPARAM, key: ShanjieKey, s: &Snapshot) -> bool {
    (0x60..=0x6f).contains(&vk.0)
        && key.modifiers & 14 == 0
        && !((0x60..=0x69).contains(&vk.0)
            && !s.candidates.is_empty()
            && (!s.prediction || s.selected.is_some()))
}
fn translate(vk: WPARAM, flags: LPARAM) -> Option<ShanjieKey> {
    let mut key = ShanjieKey {
        kind: 0,
        ch: 0,
        modifiers: 0,
    };
    if unsafe { crate::bridge::sj_translate(vk.0, flags.0, &mut key) } {
        Some(key)
    } else {
        None
    }
}
/// Page Up／Page Down (`Some(forward)`). They never reach the core's key table: an open list pages, otherwise the App gets them.
fn page_key(vk: WPARAM) -> Option<bool> {
    match vk.0 as u16 {
        v if v == VK_PRIOR.0 => Some(false),
        v if v == VK_NEXT.0 => Some(true),
        _ => None,
    }
}
fn pages(s: &State) -> bool {
    let mut modifiers = unsafe { crate::bridge::key_modifiers() };
    if !s.prefs.flag("input", "caps_lock_english", false) {
        modifiers &= !16;
    }
    s.pinyin.pending.is_empty()
        && if s.special.mode != 0 { s.special.grid() && modifiers == 0 }
        else { input::pages_candidates(&if s.associated.active() { s.associated.view() } else { s.snapshot.clone() }, modifiers) }
}
pub(super) enum KeyAction {
    Pass,
    Ime,
    English(char),
    ComposedAscii(ShanjieKey),
}

impl KeyAction {
    fn ime(handled: bool) -> Self {
        if handled { Self::Ime } else { Self::Pass }
    }
}

fn ascii_key(vk: WPARAM, flags: LPARAM) -> Result<Option<char>> {
    let mut keyboard = [0u8; 256];
    let mut text = [0u16; 4];
    let length = unsafe {
        GetKeyboardState(&mut keyboard)?;
        ToUnicodeEx(
            vk.0 as u32,
            ((flags.0 >> 16) & 255) as u32,
            &keyboard,
            &mut text,
            4,
            Some(GetKeyboardLayout(0)),
        )
    };
    Ok((length == 1 && (32..=126).contains(&text[0])).then(|| text[0] as u8 as char))
}

fn left_context(context: &ITfContext, cookie: u32) -> Result<String> {
    unsafe {
        let left = range(selection(context, cookie)?);
        left.Collapse(cookie, TF_ANCHOR_START)?;
        let mut moved = 0;
        // Read the upstream shell's 256 UTF-16 units, then pass only
        // the current line and the core's last 64 Unicode scalars.
        left.ShiftStart(cookie, -256, &mut moved, std::ptr::null())?;
        let mut text = [0u16; 256];
        let mut count = 0;
        left.GetText(cookie, 0, &mut text, &mut count)?;
        let mut units = &text[..count as usize];
        if units.first().is_some_and(|u| (0xdc00..=0xdfff).contains(u)) {
            units = &units[1..];
        }
        if units.last().is_some_and(|u| (0xd800..=0xdbff).contains(u)) {
            units = &units[..units.len() - 1];
        }
        let text = String::from_utf16(units).map_err(|_| Error::from_hresult(E_INVALIDARG))?;
        let line = text.rsplit(['\r', '\n', '\u{000b}', '\u{000c}', '\u{0085}', '\u{2028}', '\u{2029}', '\0']).next().unwrap();
        Ok(line.chars().rev().take(64).collect::<Vec<_>>().into_iter().rev().collect())
    }
}

/// Only Tab actions that are known to belong to the IME may wait for a write lock.
fn tab_can_defer(s: &State, key: ShanjieKey) -> bool {
    let out = &s.snapshot;
    if s.special.mode != 0 {
        return true;
    }
    if key.modifiers & !1 != 0 || s.associated.active() || !s.pinyin.pending.is_empty() {
        return false;
    }
    if out.prediction && !out.reading_hint && !out.candidates.is_empty() {
        return key.modifiers == 0 || out.selected.is_some();
    }
    let windows = s.prefs.get("profile", "interaction", "windows") == "windows";
    input::right_action_key(&key, out, windows)
        || (!s.prefs.zhuyin_only() && input::pending(out)
            && out.english_run_utf16_len == 0 && !s.engine.mixed_pending())
}
fn held(key: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(key.0 as i32) as u16 & 0x8000 != 0 }
}
fn system_shortcut(key: WPARAM) -> bool {
    key.0 == VK_LWIN.0 as usize || key.0 == VK_RWIN.0 as usize || held(VK_LWIN) || held(VK_RWIN)
}
fn plain_shortcut(vk: WPARAM, modifier: VIRTUAL_KEY, other: VIRTUAL_KEY) -> bool {
    vk.0 == 32 && held(modifier) && !held(other) && !held(VK_MENU)
}
fn physical_shift(vk: WPARAM, flags: LPARAM) -> u32 {
    if vk.0 == 16 { unsafe { MapVirtualKeyW(((flags.0 >> 16) & 255) as u32, MAPVK_VSC_TO_VK_EX) } }
    else { vk.0 as u32 }
}
fn other_held(physical: u32) -> bool {
    (1..=254).any(|vk| vk != physical && vk != 16 && held(VIRTUAL_KEY(vk as u16)))
}
impl Data {
    fn ctrl_event(self: &Rc<Self>, context: Option<&ITfContext>, key:WPARAM, flags:LPARAM, down:bool) -> Result<()> {
        // The ready coordinator is the single gesture owner. Without it the
        // existing TSF route remains available for editable fields.
        if crate::word_helper::running(){self.ctrl_gesture.borrow_mut().reset();return Ok(());}
        let p = self.state.borrow().prefs.clone();
        if !p.flag("shortcuts","add_word",true) || p.number("shortcuts","add_word_shortcut",0)!=0 { return Ok(()); }
        let physical = if key.0==17 { if flags.0 & (1<<24)!=0 { 0xa3 } else { 0xa2 } } else { key.0 };
        let side = p.number("shortcuts","add_word_side",0);
        let pure = (side==0 || physical==if side==1 { 0xa2 } else { 0xa3 })
            && !(1..=254).any(|vk| ![17,physical].contains(&vk) && held(VIRTUAL_KEY(vk as u16)));
        let fired = self.ctrl_gesture.borrow_mut().observe(physical,down,flags.0 & (1<<30)!=0,
            super::modifiers::control_epoch(),pure,p.number("shortcuts","add_word_interval",450).clamp(200,1000));
        #[cfg(feature="input-diagnostics")]
        if crate::input_diagnostics::enabled() && [17,0xa2,0xa3].contains(&key.0) {
            crate::input_diagnostics::emit("ctrl.gesture",serde_json::json!({
                "physical_side":if physical==0xa2 {"LEFT"} else {"RIGHT"},
                "configured_side":side,"down":down,"pure":pure,"fired":fired,
                "interval":p.number("shortcuts","add_word_interval",450).clamp(200,1000),
                "observer_epoch":super::modifiers::control_epoch(),"has_context":context.is_some(),
                "message":crate::input_diagnostics::key_metadata(key.0,flags.0)
            }));
        }
        if fired { if let Some(context)=context { self.show_word(context)?; } }
        Ok(())
    }
    fn add_word_shortcut(&self, vk:WPARAM) -> bool {
        if crate::word_helper::running(){return false;}
        let s=self.state.borrow();
        s.prefs.flag("shortcuts","add_word",true) && s.prefs.number("shortcuts","add_word_shortcut",0)==1
            && vk.0==0x7b && held(VK_CONTROL) && held(VK_SHIFT) && !held(VK_MENU)
    }
    fn popup_accepts(&self, vk:WPARAM) -> bool {
        self.word_popup.borrow().as_ref().is_some_and(|p|p.active())
            && crate::word_popup::Popup::accepts(vk.0,held(VK_CONTROL),held(VK_MENU),held(VK_LWIN)||held(VK_RWIN))
    }
    fn observe_modifier(&self, key: WPARAM, down: bool) {
        if !shift(key) && self.state.borrow().shift_tap {
            self.state.borrow_mut().shift_used = true;
        }
        if !down && !shift(key) { self.state.borrow_mut().shift_used = true; }
    }
    pub(super) fn key_action(
        self: &Rc<Self>,
        context: &ITfContext,
        vk: WPARAM,
        flags: LPARAM,
    ) -> Result<KeyAction> {
        if system_shortcut(vk) {
            self.diagnostic("wants.system_shortcut",Some(context),Some(vk),Some(0));
            return Ok(KeyAction::Pass);
        }
        unsafe {
            let status = context.GetStatus()?;
            if status.dwDynamicFlags & TF_SD_READONLY != 0 {
                self.diagnostic("wants.readonly",Some(context),Some(vk),Some(0));
                return Ok(KeyAction::Pass);
            }
            if compartment(context, &GUID_COMPARTMENT_KEYBOARD_DISABLED) {
                self.diagnostic("wants.disabled",Some(context),Some(vk),Some(0));
                return Ok(KeyAction::Pass);
            }
            if compartment(context, &GUID_COMPARTMENT_EMPTYCONTEXT) {
                self.diagnostic("wants.empty_context",Some(context),Some(vk),Some(0));
                return Ok(KeyAction::Pass);
            }
            if vk.0 == VK_ESCAPE.0 as usize && (self.is_retiring(context) || !self.recovery.borrow().is_empty() || self.profile_update.borrow().is_some()) { return Ok(KeyAction::Ime); }
            if self.add_word_shortcut(vk) || self.popup_accepts(vk) { return Ok(KeyAction::Ime); }
            let s = self.state.borrow();
            let p = &s.prefs;
            let physical = if vk.0 == 16 {
                MapVirtualKeyW(((flags.0 >> 16) & 255) as u32, MAPVK_VSC_TO_VK_EX)
            } else {
                vk.0 as u32
            };
            let side = p.number("shortcuts", "shift_side", 0);
            #[cfg(feature = "input-diagnostics")]
            if shift(vk) {
                self.diagnostic_shift_probe(vk,flags,physical,side,p.flag("shortcuts","shift_toggle",true));
            }
            if p.flag("shortcuts", "shift_toggle", true)
                && shift(vk)
                && (side == 0 || physical == if side == 1 { 160 } else { 161 })
                && !held(VK_CONTROL)
                && !held(VK_MENU)
            {
                return Ok(KeyAction::Ime);
            }
            if (p.flag("shortcuts", "ctrl_space_toggle", false)
                && plain_shortcut(vk, VK_CONTROL, VK_SHIFT))
                || ((s.snapshot.english_run_utf16_len != 0 || p.flag("shortcuts", "shift_space_toggle", true))
                    && plain_shortcut(vk, VK_SHIFT, VK_CONTROL))
            {
                return Ok(KeyAction::Ime);
            }
            let Some(mut key) = translate(vk, flags) else {
                self.ascii_spacing_continuation.set(false);
                if page_key(vk).is_some() && s.context.as_ref() == Some(context) && pages(&s) {
                    return Ok(KeyAction::Ime);
                }
                return Ok(KeyAction::Pass);
            };
            let chinese = s
                .thread
                .as_ref()
                .is_some_and(|t| compartment(t, &GUID_COMPARTMENT_KEYBOARD_OPENCLOSE));
            if !chinese && s.shift_ascii && s.context.as_ref() == Some(context) {
                if key.modifiers & 14 != 0 {
                    return Ok(KeyAction::Pass);
                }
                if key.kind == 1 {
                    let Some(ch) = ascii_key(vk, flags)? else { return Ok(KeyAction::Pass); };
                    key.ch = ch as u32;
                } else if key.kind > 12 || key.modifiers & 1 != 0 {
                    return Ok(KeyAction::Pass);
                }
                key.modifiers = 0;
                return Ok(KeyAction::ComposedAscii(key));
            }
            if s.full_width && !chinese && !held(VK_CONTROL) && !held(VK_MENU) {
                return Ok(KeyAction::ime([1, 2].contains(&key.kind)));
            }
            if !chinese {
                if s.full_width || key.kind != 1 || key.modifiers & 14 != 0 {
                    self.ascii_spacing_continuation.set(false);
                    return Ok(KeyAction::Pass);
                }
                if !self.ascii_spacing_host || !p.flag("input", "cjk_spacing", false)
                    || !s.snapshot.preedit.is_empty() || s.composition.is_some()
                    || (s.context.as_ref() == Some(context) && self.ascii_spacing_continuation.get())
                {
                    return Ok(KeyAction::Pass);
                }
                return Ok(ascii_key(vk, flags).ok().flatten().filter(char::is_ascii_alphanumeric)
                    .map_or(KeyAction::Pass, KeyAction::English));
            }
            if !p.flag("input", "caps_lock_english", false) {
                key.modifiers &= !16;
            }
            if s.special.mode == 0 && numpad_literal(vk, key, &s.snapshot) {
                return Ok(KeyAction::Ime);
            }
            if Special::starts(key, p) {
                return Ok(KeyAction::Ime);
            }
            if key.modifiers & 12 != 0 {
                return Ok(KeyAction::Pass);
            }
            if key.modifiers & 2 != 0 {
                if s.special.mode != 0 {
                    return Ok(KeyAction::Pass);
                }
                return Ok(KeyAction::ime((p.flag("shortcuts", "ctrl_punctuation", true)
                    && input::is_punctuation(key))
                    || (p.flag("shortcuts", "ctrl_backslash", false)
                        && key.kind == 1
                        && key.ch == 92
                        && key.modifiers == 2)
                    || (p.flag("shortcuts", "forget_candidate", false)
                        && p.flag("input", "learning", true)
                        && key.kind == 4
                        && key.modifiers == 3
                        && s.snapshot.selected.is_some())));
            }
            if key.kind == 13 {
                return Ok(KeyAction::ime(s.context.as_ref() == Some(context)
                    && (!s.snapshot.preedit.is_empty() || tab_can_defer(&s, key))));
            }
            if s.associated.handles(key)
                || s.pinyin.handles(key)
                || s.special.mode != 0
                || !s.snapshot.preedit.is_empty()
                || ((2..=13).contains(&key.kind) && !self.recovery.borrow().is_empty())
            {
                return Ok(KeyAction::Ime);
            }
            Ok(KeyAction::ime(key.kind == 1
                && (key.modifiers & 30 == 0
                    || (p.flag("input", "caps_lock_english", false)
                        && key.modifiers & 16 != 0
                        && key.modifiers & 14 == 0)
                    || (p.flag("shortcuts", "ctrl_punctuation", true)
                        && input::is_punctuation(key)))))
        }
    }
    pub(super) fn can_defer_tab(&self, vk: WPARAM, flags: LPARAM) -> bool {
        let s = self.state.borrow();
        let mut key = translate(vk, flags).expect("Tab has a TSF key mapping");
        if !s.prefs.flag("input", "caps_lock_english", false) {
            key.modifiers &= !16;
        }
        tab_can_defer(&s, key)
    }
    pub(super) fn shift_down(&self, vk: WPARAM, flags: LPARAM) {
        if self.state.borrow().shift_tap && self.state.borrow().shift_physical != physical_shift(vk,flags) {
            self.state.borrow_mut().shift_used = true;
        }
        if flags.0 & (1 << 30) == 0 && !self.state.borrow().shift_tap {
            let physical = physical_shift(vk, flags);
            let mut s = self.state.borrow_mut();
            s.shift_tap = true;
            s.shift_used = other_held(physical);
            s.shift_physical = physical;
            s.shift_epoch = super::modifiers::epoch();
        }
    }
    pub(super) fn insert_english_spacing(self: &Rc<Self>, context: &ITfContext, ch: char) -> bool {
        if self.watch(context).is_err() {
            return false;
        }
        let inserted = Rc::new(std::cell::Cell::new(false));
        let result = inserted.clone();
        let target = context.clone();
        let data = self.clone();
        // Optional formatting must either complete synchronously or leave the original key to the host.
        let _ = self.request(context, TF_ES_SYNC | TF_ES_READWRITE, move |cookie| {
            if unsafe { super::privacy::private_scope(&target, cookie)? } {
                return Ok(());
            }
            let previous = left_context(&target, cookie)?;
            if shanjie_shell::spacing::last(&previous).is_some_and(shanjie_shell::spacing::is_han) {
                unsafe {
                    target.cast::<ITfInsertAtSelection>()?
                        .InsertTextAtSelection(cookie, INSERT_TEXT_AT_SELECTION_FLAGS(0), &[b' ' as u16, ch as u16])?;
                }
                result.set(true);
            }
            data.ascii_spacing_continuation.set(true);
            Ok(())
        });
        inserted.get()
    }

    pub(super) fn key_down(
        self: &Rc<Self>,
        context: &ITfContext,
        cookie: u32,
        vk: WPARAM,
        flags: LPARAM,
    ) -> Result<bool> {
        self.mode_revision.set(self.mode_revision.get() + 1);
        unsafe { self.indicator.borrow_mut().hide(); }
        match self.key_action(context, vk, flags)? {
            KeyAction::Ime => {}
            KeyAction::ComposedAscii(key) => {
                let out = output(self.state.borrow_mut().engine.key(key))?;
                let handled = out.handled;
                self.apply(context, cookie, out, false)?;
                return Ok(handled);
            }
            _ => return Ok(false),
        }
        let p = self.state.borrow().prefs.clone();
        if p.flag("shortcuts", "ctrl_space_toggle", false)
            && plain_shortcut(vk, VK_CONTROL, VK_SHIFT)
        {
            if flags.0 & (1 << 30) == 0 {
                self.toggle_in_session(context, cookie, !self.chinese(), ModeSwitch::Command)?;
            }
            return Ok(true);
        }
        let english_run = self.state.borrow().snapshot.english_run_utf16_len != 0;
        if plain_shortcut(vk, VK_SHIFT, VK_CONTROL) && english_run {
            let out = output(self.state.borrow_mut().engine.perform(crate::broker::Op::Space))?;
            self.apply(context, cookie, out, false)?;
            return Ok(true);
        }
        if p.flag("shortcuts", "shift_space_toggle", true) && plain_shortcut(vk, VK_SHIFT, VK_CONTROL) {
            if flags.0 & (1 << 30) == 0 {
                let width = self.state.borrow().full_width;
                self.state.borrow_mut().full_width = !width;
                self.set_mode(self.chinese())?;
                let mut out = self.state.borrow().snapshot.clone();
                if !out.preedit.is_empty() {
                    out.commit.clear();
                    out.handled = true;
                    self.apply(context, cookie, out, false)?;
                }
            }
            return Ok(true);
        }
        // The host can also change the open/close compartment directly.
        if self.state.borrow().shift_ascii && self.chinese() {
            let out = {
                let mut s = self.state.borrow_mut();
                let out = output(s.engine.perform(crate::broker::Op::ShiftMode { to_english: false }))?;
                s.shift_ascii = false;
                out
            };
            self.apply(context, cookie, out, false)?;
        }
        if let Some(forward) = page_key(vk) {
            let wrap = p.flag("candidates", "wrap_pages", true);
            let out = {
                let mut s = self.state.borrow_mut();
                if s.special.mode != 0 {
                    s.special.page(forward, wrap)
                } else if s.associated.active() {
                    s.associated.page(forward, wrap)
                } else {
                    output(s.engine.perform(crate::broker::Op::Page { forward, wrap }))?
                }
            };
            self.apply(context, cookie, out, false)?;
            return Ok(true);
        }
        let mut key = translate(vk, flags).ok_or(E_FAIL)?;
        if !p.flag("input", "caps_lock_english", false) {
            key.modifiers &= !16;
        }
        let state = self.state.borrow().snapshot.clone();
        let closed = state.candidates.is_empty() || (state.prediction && state.selected.is_none());
        if key.kind == 6
            && closed
            && !self.state.borrow().associated.active()
            && self.state.borrow().special.mode == 0
        {
            let escape = p.get("input", "escape", "staged");
            if escape == "ignore" {
                return Ok(true);
            }
            if escape == "clear" {
                let mut out = {
                    let mut s = self.state.borrow_mut();
                    s.pinyin.clear();
                    s.raw_reading.clear();
                    output(s.engine.reset(true))?
                };
                out.handled = true;
                self.apply(context, cookie, out, false)?;
                return Ok(true);
            }
        }
        // During code entry a keypad digit is part of the code, handled with the special input below.
        let numpad = self.chinese() && self.state.borrow().special.mode == 0 && numpad_literal(vk, key, &state);
        if numpad || (p.flag("shortcuts", "ctrl_punctuation", true) && input::is_punctuation(key)) {
            let mark = if numpad { char::from_u32(key.ch).unwrap().to_string() } else { input::punctuation(key).into() };
            let out = {
                let mut s = self.state.borrow_mut();
                let mut converted = Snapshot::default();
                let unfinished = numpad && s.pinyin.pending.is_empty() && input::pending(&s.snapshot);
                if !s.pinyin.pending.is_empty() {
                    let state = s.snapshot.clone();
                    let super::service::State { pinyin, engine, .. } = &mut *s;
                    converted = output(pinyin.key(
                        ShanjieKey {
                            kind: 2,
                            ch: 0,
                            modifiers: 0,
                        },
                        engine,
                        state,
                        p.flag("input", "alphanumeric", true),
                        true,
                    ))?;
                    if !pinyin.pending.is_empty() {
                        drop(s);
                        self.apply(context, cookie, converted, false)?;
                        return Ok(true);
                    }
                }
                s.raw_reading.clear();
                s.associated.clear();
                // A keypad character must not drop an unfinished reading: commit it, then the character.
                let mut out = if unfinished {
                    let mut out = output(s.engine.reset(false))?;
                    out.commit.push_str(&mark);
                    out
                } else {
                    output(s.engine.perform(crate::broker::Op::Punctuation(mark)))?
                };
                out.commit = converted.commit + &out.commit;
                out
            };
            self.apply(context, cookie, out, false)?;
            return Ok(true);
        }
        let space_candidates = !p.zhuyin_only() && p.flag("candidates", "space_operates", false);
        let trigger = if space_candidates {
            p.get("candidates", "open", "down")
        } else {
            "down"
        };
        if key.kind == 2
            && key.modifiers == 0
            && self.state.borrow().special.mode == 0
            && self.state.borrow().pinyin.pending.is_empty()
            && !input::pending(&state)
            && !self.state.borrow().engine.mixed_pending()
            && !(space_candidates && (!closed || trigger != "down"))
        {
            let out = {
                let mut s = self.state.borrow_mut();
                s.associated.clear();
                s.association_caret = None;
                s.raw_reading.clear();
                if !p.zhuyin_only() && p.flag("input", "space_commits", false) {
                    let mut out = output(s.engine.reset(false))?;
                    out.handled = true;
                    if p.flag("input", "space_after_commit", false) {
                        out.commit.push(' ');
                    }
                    out
                } else {
                    output(s.engine.perform(crate::broker::Op::Space))?
                }
            };
            self.apply(context, cookie, out, false)?;
            return Ok(true);
        }
        if self.state.borrow().associated.handles(key) {
            if key.kind == 2
                && (!p.flag("candidates", "space_pages", true)
                    || (!p.flag("candidates", "wrap_pages", true)
                        && state.first + input::CANDIDATE_PAGE_SIZE as u32 >= state.total))
            {
                return Ok(true);
            }
            let out = {
                let mut s = self.state.borrow_mut();
                if key.kind == 1 {
                    pick_associated(&mut s, input::candidate_digit(key.ch).unwrap() as u32)?
                } else {
                    s.associated.key(key)
                }
            };
            self.apply(context, cookie, out, false)?;
            return Ok(true);
        }
        if self.state.borrow().associated.active() {
            let mut s = self.state.borrow_mut();
            s.associated.clear();
            s.association_caret = None;
            s.snapshot.associated = false;
            s.snapshot.candidates.clear();
            if let Some(c) = &s.candidates {
                c.data.close();
            }
        }
        if self.state.borrow().special.mode == 0 && !Special::starts(key, &p) && self.state.borrow().pinyin.handles(key) {
            let out = {
                let mut s = self.state.borrow_mut();
                let state = s.snapshot.clone();
                let super::service::State { pinyin, engine, .. } = &mut *s;
                output(pinyin.key(
                    key,
                    engine,
                    state,
                    p.flag("input", "alphanumeric", true),
                    p.flag("input", "pinyin_space_converts", false),
                ))?
            };
            self.apply(context, cookie, out, false)?;
            return Ok(true);
        }
        if self.state.borrow().special.mode != 0 || Special::starts(key, &p) {
            let out = {
                let mut s = self.state.borrow_mut();
                let pending = if s.special.mode == 0 {
                    let mut pending = output(s.engine.reset(false))?;
                    if !s.pinyin.pending.is_empty() { pending.commit = s.snapshot.preedit.clone(); }
                    s.pinyin.clear();
                    s.raw_reading.clear();
                    pending
                } else {
                    Snapshot::default()
                };
                let backquote = s.special.mode == 1;
                let mut out = s.special.key(key, &p);
                if backquote && s.special.mode == 0 && !out.preedit.is_empty() {
                    out = output(s.engine.perform(crate::broker::Op::Punctuation(out.preedit)))?;
                }
                out.commit = pending.commit + &out.commit;
                out
            };
            self.apply(context, cookie, out, false)?;
            return Ok(true);
        }
        let selected = !state.candidates.is_empty()
            && state.selected.is_some()
            && key.modifiers == 0
            && (key.kind == 3 || (key.kind == 1 && input::candidate_digit(key.ch).is_some()));
        let right = input::right_action_key(&key, &state, p.get("profile", "interaction", "windows") == "windows");
        let action = p.get("candidates", "right_action", "none");
        let page_right = right && action == "page";
        let expand_right = right && action == "expand" && state.columns == 0;
        key = input::candidate_key(
            key,
            &state,
            p.get("profile", "interaction", "windows") == "windows",
        );
        if expand_right { key.kind = 10; }
        if p.flag("shortcuts", "forget_candidate", false)
            && p.flag("input", "learning", true)
            && key.kind == 4
            && key.modifiers == 3
            && state.selected.is_some()
        {
            key.modifiers = 8;
        }
        let english = p.flag("input", "caps_lock_english", false)
            && key.modifiers & 16 != 0
            && key.modifiers & 14 == 0
            && [1, 2].contains(&key.kind);
        let mixed_letter = (p.flag("input", "mixed_input", false) || (p.flag("input","upstream_english",false) && crate::installation::layout(p.number("input","keyboard",0),self.state.borrow().profile_layout,crate::installation::available())==0))
            && p.number("input", "keyboard", 0) < 3
            && key.kind == 1
            && (key.ch as u8).is_ascii_alphabetic()
            && key.modifiers & 14 == 0
            && !english;
        let latin = if mixed_letter {
            let mut keyboard = [0u8; 256];
            let mut text = [0u16; 4];
            unsafe {
                GetKeyboardState(&mut keyboard)?;
                let n = ToUnicodeEx(
                    vk.0 as u32,
                    ((flags.0 >> 16) & 255) as u32,
                    &keyboard,
                    &mut text,
                    4,
                    Some(GetKeyboardLayout(0)),
                );
                (n == 1)
                    .then(|| char::from_u32(text[0] as u32))
                    .flatten()
                    .filter(|ch| ch.is_ascii_alphabetic())
            }
        } else {
            None
        };
        if page_right {
            key.kind = 2;
        }
        let ascii = !mixed_letter
            && key.kind == 1
            && key.modifiers == 1
            && !p.shift_punctuation(key.ch as u8 as char)
            && shanjie_shell::half_punctuation::selected(p.half_punct_mask(), key.ch as u8 as char, true).is_none();
        if (self.state.borrow().full_width && !self.chinese()) || english || ascii {
            let Some(ch) = ascii_key(vk, flags)? else {
                return Ok(false);
            };
            let mut out = if ascii && !english && self.chinese() {
                output(self.state.borrow_mut().engine.perform(crate::broker::Op::Punctuation(ch.to_string())))?
            } else {
                let mut out = output(self.state.borrow_mut().engine.reset(false))?;
                out.commit.push(ch);
                out
            };
            out.handled = true;
            self.apply(context, cookie, out, false)?;
            return Ok(true);
        }
        if !state.prediction
            && key.kind == 2
            && !state.candidates.is_empty()
            && ((!page_right && !p.flag("candidates", "space_pages", true))
                || (!p.flag("candidates", "wrap_pages", true)
                    && state.first + (state.selected.unwrap_or(0) / input::CANDIDATE_PAGE_SIZE + 1) as u32 * input::CANDIDATE_PAGE_SIZE as u32
                        >= state.total))
        {
            return Ok(true);
        }
        let delete = p.flag("candidates", "backspace_deletes", false)
            && !state.prediction
            && !state.candidates.is_empty()
            && key.kind == 4
            && key.modifiers == 0;
        let mixed_pending = self.state.borrow().engine.mixed_pending();
        let bypass = key.modifiers == 0
            && closed
            && !state.preedit.is_empty()
            && !input::pending(&state)
            && !mixed_pending
            && key.kind == 10
            && trigger == "space";
        let cycle = !p.zhuyin_only() && p.flag("candidates", "up_cycles", true)
            && key.kind == 9
            && key.modifiers == 0
            && closed
            && !state.preedit.is_empty()
            && !input::pending(&state);
        let cycle = cycle && !mixed_pending;
        {
            let composing = !self.state.borrow().snapshot.preedit.is_empty();
            if !composing {
                // A composition starts here: what was before the cursor last time is no longer known.
                self.state.borrow_mut().spacing_prev = None;
            }
            let spacing = p.flag("input", "cjk_spacing", false);
            if !composing && self.state.borrow().engine.privacy_allowed() && (p.flag("input", "context", true) || spacing) {
                let value = left_context(context, cookie).unwrap_or_default();
                if spacing {
                    self.state.borrow_mut().spacing_prev = shanjie_shell::spacing::last(&value);
                }
                if p.flag("input", "context", true) {
                    output(self.state.borrow_mut().engine.perform(crate::broker::Op::Context(value)))?;
                }
            }
            let out = {
                let mut s = self.state.borrow_mut();
                let mut out = if bypass {
                    let mut out = output(s.engine.reset(false))?;
                    out.handled =
                        key.kind == 2 && !p.flag("input", "space_after_commit", false);
                    out
                } else if cycle {
                    output(s.engine.perform(crate::broker::Op::Cycle))?
                } else {
                    let mut raw = s.raw_reading.clone();
                    if key.kind == 4 {
                        raw.pop();
                    }
                    if key.kind == 1 && key.modifiers == 0 {
                        raw.push(key.ch as u8 as char);
                    } else if key.kind == 2 && key.modifiers == 0 {
                        raw.push(' ');
                    }
                    let out = if let Some(out) = s.engine.key_with_latin(key, latin) {
                        out
                    } else {
                        // Raw-reading fallback is only for invalid phonetic input.
                        // Transport failure or a busy learning writer retains the key.
                        if s.engine.failure() != Some(crate::engine::Failure::Failed) {
                            return Err(E_FAIL.into());
                        }
                        if !p.flag("input", "alphanumeric", true)
                            || raw.is_empty()
                            || !input::pending(&s.snapshot)
                        {
                            return Err(E_FAIL.into());
                        }
                        let mut units: Vec<_> = s.snapshot.preedit.encode_utf16().collect();
                        let end = (s.snapshot.cursor as usize).min(units.len());
                        let mut start = end;
                        while start > 0
                            && ((0x3105..=0x312f).contains(&units[start - 1])
                                || [0x2ca, 0x2c7, 0x2cb, 0x2d9].contains(&units[start - 1]))
                        {
                            start -= 1;
                        }
                        units.splice(start..end, raw.encode_utf16());
                        Snapshot {
                            handled: true,
                            commit: String::from_utf16(&units).unwrap(),
                            ..Default::default()
                        }
                    };
                    s.raw_reading = if input::pending(&out) {
                        raw
                    } else {
                        String::new()
                    };
                    out
                };
                if delete {
                    out = output(s.engine.key(key))?;
                }
                if !p.zhuyin_only() && key.kind == 2 && key.modifiers == 0
                    && !p.flag("input", "space_inputs_zhuyin", true)
                    && p.flag("input", "space_commits", false)
                    && !input::pending(&out) && out.preedit.ends_with(' ') {
                    let committed = out.commit;
                    out = output(s.engine.reset(false))?;
                    out.commit = committed + &out.commit;
                }
                if p.flag("candidates", "enter_commits", true)
                    && selected
                    && key.kind == 3
                    && key.modifiers == 0
                    && out.candidates.is_empty()
                    && !input::pending(&out)
                    && !out.preedit.is_empty()
                {
                    let committed = out.commit;
                    out = output(s.engine.key(key))?;
                    out.commit = committed + &out.commit;
                }
                out
            };
            let was_handled = out.handled;
            self.apply(
                context,
                cookie,
                out,
                selected && !state.prediction && key.kind != 3,
            )?;
            Ok(was_handled)
        }
    }
}

impl ITfKeyEventSink_Impl for Service_Impl {
    fn OnSetFocus(&self, focused: BOOL) -> Result<()> {
        self.data.diagnostic("key_focus",None,None,Some(focused.0));
        if !focused.as_bool() {
            self.data.cancel()?;
        }
        Ok(())
    }
    fn OnTestKeyDown(&self, context: Ref<ITfContext>, key: WPARAM, flags: LPARAM) -> Result<BOOL> {
        self.data.diagnostic("test_down.enter",context.as_ref(),Some(key),None);
        self.data.key_handoff(context.as_ref())?;
        self.data.observe_modifier(key, true);
        self.data.ctrl_event(context.as_ref(),key,flags,true)?;
        if !self.data.popup_accepts(key) && ![16,17,160,161,162,163].contains(&key.0) {
            self.data.close_word();
        }
        if system_shortcut(key) {
            self.data.ascii_spacing_continuation.set(false);
            return Ok(false.into());
        }
        self.data.poll_rebuild_before_key();
        let result=self.data.key_action(context.ok()?, key, flags).map(|action| !matches!(action, KeyAction::Pass));
        self.data.diagnostic("test_down.exit",context.as_ref(),Some(key),Some(match &result{Ok(v)=>*v as i32,Err(e)=>e.code().0}));
        Ok(result?.into())
    }
    fn OnTestKeyUp(&self, context: Ref<ITfContext>, key: WPARAM, flags: LPARAM) -> Result<BOOL> {
        self.data.diagnostic("test_up.enter",context.as_ref(),Some(key),None);
        self.data.key_handoff(context.as_ref())?;
        self.data.observe_modifier(key, false);
        self.data.ctrl_event(context.as_ref(),key,flags,false)?;
        let result=shift(key) && self.data.state.borrow().shift_tap;
        self.data.diagnostic("test_up.exit",context.as_ref(),Some(key),Some(result as i32));
        Ok(result.into())
    }
    fn OnKeyDown(&self, context: Ref<ITfContext>, key: WPARAM, flags: LPARAM) -> Result<BOOL> {
        self.data.diagnostic("down.enter",context.as_ref(),Some(key),None);
        self.data.key_handoff(context.as_ref())?;
        self.data.poll_rebuild_before_key();
        self.data.observe_modifier(key, true);
        self.data.ctrl_event(context.as_ref(),key,flags,true)?;
        if self.data.add_word_shortcut(key) {
            if flags.0 & (1<<30)==0 { self.data.show_word(context.ok()?)?; }
            return Ok(true.into());
        }
        if self.data.popup_accepts(key) {
            let ch=translate(key,flags).and_then(|k|char::from_u32(k.ch));
            if let Some(popup)=self.data.word_popup.borrow().as_ref() { popup.key(key.0,ch,held(VK_CONTROL)); }
            return Ok(true.into());
        }
        if system_shortcut(key) {
            self.data.ascii_spacing_continuation.set(false);
            return Ok(false.into());
        }
        #[cfg(feature = "rerank-timing")]
        let (tip_seq, tip_is_enter) = {
            let seq = crate::rerank_timing::next_tip_key_seq();
            let is_enter = (key.0 == VK_RETURN.0 as usize) as u8;
            crate::rerank_timing::record(
                crate::rerank_timing::ROLE_TIP,
                crate::rerank_timing::EV_KEY_START,
                seq,
                0,
                0,
                0,
                is_enter,
                0,
            );
            (seq, is_enter)
        };
        let result=self.data.dispatch_key(context.ok()?, key, flags);
        #[cfg(feature = "rerank-timing")]
        {
            let (pending, job_id) = self.data.state.try_borrow().map_or((false, 0), |s| {
                (s.snapshot.rerank, s.engine.current_rerank_job_id().unwrap_or(0))
            });
            let handled_flag = result.as_ref().map_or(0u16, |v| *v as u16);
            crate::rerank_timing::record(
                crate::rerank_timing::ROLE_TIP,
                crate::rerank_timing::EV_KEY_END,
                tip_seq,
                job_id,
                0,
                0,
                tip_is_enter | ((pending as u8) << 1),
                handled_flag,
            );
        }
        self.data.diagnostic("down.exit",context.as_ref(),Some(key),Some(match &result{Ok(v)=>*v as i32,Err(e)=>e.code().0}));
        match result {
            Ok(handled) => Ok(handled.into()),
            Err(e) => {
                super::trace(format_args!("key: {e}"));
                Ok((key.0 != VK_TAB.0 as usize).into())
            }
        }
    }
    fn OnKeyUp(&self, context: Ref<ITfContext>, key: WPARAM, flags: LPARAM) -> Result<BOOL> {
        self.data.diagnostic("up.enter",context.as_ref(),Some(key),None);
        self.data.key_handoff(context.as_ref())?;
        self.data.observe_modifier(key, false);
        self.data.ctrl_event(context.as_ref(),key,flags,false)?;
        if shift(key) && self.data.state.borrow().shift_tap {
            #[cfg(feature="input-diagnostics")]
            if crate::input_diagnostics::enabled(){
                let s=self.data.state.borrow();
                crate::input_diagnostics::emit("shift.decision",serde_json::json!({
                    "physical_released":physical_shift(key,flags),"physical_started":s.shift_physical,
                    "used":s.shift_used,"epoch_started":s.shift_epoch,"epoch_now":super::modifiers::epoch(),
                    "other_key_held":other_held(s.shift_physical)}));
            }
            let toggle = {
                let mut s = self.data.state.borrow_mut();
                s.shift_tap = false;
                let toggle = !s.shift_used && s.shift_epoch == super::modifiers::epoch()
                    && s.shift_physical == physical_shift(key, flags) && !other_held(s.shift_physical);
                s.shift_used = false;
                toggle
            };
            if toggle {
                self.data.diagnostic("shift.toggle",context.as_ref(),Some(key),Some(1));
                self.data.toggle(context.as_ref().cloned(), ModeSwitch::Shift)?;
            } else {
                self.data.diagnostic("shift.cancelled",context.as_ref(),Some(key),Some(0));
            }
            self.data.diagnostic("up.exit",context.as_ref(),Some(key),Some(1));
            return Ok(true.into());
        }
        self.data.diagnostic("up.exit",context.as_ref(),Some(key),Some(0));
        Ok(false.into())
    }
    fn OnPreservedKey(&self, _: Ref<ITfContext>, _: *const GUID) -> Result<BOOL> {
        Ok(false.into())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keypad_literals_preserve_candidate_selection() {
        let mut key = ShanjieKey { kind: 1, ch: 49, modifiers: 0 };
        let mut state = Snapshot::default();
        for vk in 0x60..=0x6f { assert!(numpad_literal(WPARAM(vk), key, &state)); }
        for vk in [0x30, 0x39, 0x5f, 0x70, 0x20] { assert!(!numpad_literal(WPARAM(vk), key, &state)); }
        state.candidates = vec!["你".into()]; state.selected = Some(0);
        for vk in 0x60..=0x69 { assert!(!numpad_literal(WPARAM(vk), key, &state)); }
        for vk in [0x6a, 0x6b, 0x6d, 0x6e, 0x6f] { assert!(numpad_literal(WPARAM(vk), key, &state)); }
        state.prediction = true; state.selected = None;
        assert!(numpad_literal(WPARAM(0x61), key, &state));
        for modifiers in [2, 4, 8] { key.modifiers = modifiers; assert!(!numpad_literal(WPARAM(0x61), key, &state)); }
    }
}
