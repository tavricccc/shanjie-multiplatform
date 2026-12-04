use super::{candidates::{self, CandidateAction}, mode, resident, Count};
use crate::{
    engine::{Engine, Snapshot},
    input::{Associated, Pinyin, Special},
    native::{ControlChannel, Indicator},
    profile::{self, Document},
};
use shanjie_core::{engine::KeyKind, ffi::*};
use std::{
    cell::{Cell, RefCell},
    ffi::{c_void, CString},
    path::PathBuf,
    rc::Rc,
};
use windows::{
    core::*,
    Win32::{
        Foundation::*,
        System::{Com::*, Variant::*},
        UI::{HiDpi::*, Shell::ShellExecuteW, TextServices::*, WindowsAndMessaging::*},
    },
};

pub fn output(s: Option<Snapshot>) -> Result<Snapshot> {
    s.ok_or(E_FAIL.into())
}
pub unsafe fn compartment(owner: &impl Interface, id: &GUID) -> bool {
    let get = || -> Result<bool> {
        let manager: ITfCompartmentMgr = owner.cast()?;
        let value = manager.GetCompartment(id)?.GetValue()?;
        Ok(i32::try_from(&value)? != 0)
    };
    get().unwrap_or(false)
}
pub unsafe fn selection(context: &ITfContext, cookie: u32) -> Result<TF_SELECTION> {
    let mut values = [TF_SELECTION::default()];
    let mut fetched = 0;
    context.GetSelection(cookie, TF_DEFAULT_SELECTION, &mut values, &mut fetched)?;
    if fetched == 0 {
        return Err(E_FAIL.into());
    }
    Ok(std::mem::take(&mut values[0]))
}
pub fn range(s: TF_SELECTION) -> ITfRange {
    std::mem::ManuallyDrop::into_inner(s.range).unwrap()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ModeSwitch {
    Command,
    Shift,
}

pub struct State {
    pub thread: Option<ITfThreadMgr>,
    pub client: u32,
    pub context: Option<ITfContext>,
    pub composition: Option<ITfComposition>,
    thread_sink: u32,
    focus_sink: u32,
    layout_sink: u32,
    text_sink: u32,
    pub candidates: Option<candidates::Handle>,
    button: Option<ITfLangBarItemButton>,
    bar: Option<ITfLangBarItemMgr>,
    pub(super) watcher: Option<Box<ControlChannel>>,
    pub engine: Engine,
    preload: Option<resident::Pending>,
    pub pinyin: Pinyin,
    pub special: Special,
    pub associated: Associated,
    pub association_caret: Option<ITfRange>,
    pub snapshot: Snapshot,
    pub prefs: Document,
    pub data: PathBuf,
    binary: PathBuf,
    pub(super) profile_layout: u32,
    pub full_width: bool,
    pub shift_tap: bool,
    pub shift_used: bool,
    pub shift_physical: u32,
    pub shift_epoch: u64,
    /// The current composition is still being edited after a Shift tap to English.
    pub(super) shift_ascii: bool,
    observer: Option<super::modifiers::Observer>,
    pub raw_reading: String,
    /// The character before the cursor for 中英文之間自動加空格 (upstream cjk-spacing section 1); `None` when unknown.
    pub spacing_prev: Option<char>,
}
impl Default for State {
    fn default() -> Self {
        Self {
            thread: None,
            client: 0,
            context: None,
            composition: None,
            thread_sink: TF_INVALID_COOKIE,
            focus_sink: TF_INVALID_COOKIE,
            layout_sink: TF_INVALID_COOKIE,
            text_sink: TF_INVALID_COOKIE,
            candidates: None,
            button: None,
            bar: None,
            watcher: None,
            engine: Engine::default(),
            preload: None,
            pinyin: Pinyin::default(),
            special: Special::default(),
            associated: Associated::default(),
            association_caret: None,
            snapshot: Snapshot::default(),
            prefs: Document::default(),
            data: PathBuf::new(),
            binary: PathBuf::new(),
            profile_layout: 0,
            full_width: false,
            shift_tap: false,
            shift_used: false,
            shift_physical: 0,
            shift_epoch: 0,
            shift_ascii: false,
            observer: None,
            raw_reading: String::new(),
            spacing_prev: None,
        }
    }
}
impl State {
    fn phonetic_shift(&self) -> bool {
        self.prefs.number("input", "keyboard", 0) < 3
            && !self.prefs.zhuyin_only()
            && self.special.mode == 0
            && self.engine.privacy_allowed()
    }
    pub(super) fn core_config(&self) -> resident::Config {
        resident::Config::new(&self.data, &self.prefs, self.profile_layout)
    }
    fn retire_core(&mut self) {
        resident::retire((std::mem::take(&mut self.engine), self.preload.take()));
    }
    fn park_engine(&mut self) {
        if self.engine.is_open() {
            resident::park(
                self.core_config(),
                std::mem::take(&mut self.engine),
                std::mem::take(&mut self.pinyin),
            );
        } else if let Some(pending) = self.preload.take() {
            pending.park();
        }
    }
}
impl Drop for State {
    fn drop(&mut self) {
        self.park_engine();
    }
}
pub struct Data {
    pub state: RefCell<State>,
    pub(super) active_word_atom: Cell<Option<u32>>,
    pub ending: Cell<bool>,
    pub editing: Cell<bool>,
    pub mode_revision: Cell<u64>,
    pub(super) ascii_spacing_host: bool,
    pub(super) ascii_spacing_continuation: Cell<bool>,
    pub(super) profile_update: RefCell<Option<super::profile_refresh::Pending>>,
    pub(super) generation: Cell<u64>,
    pub(super) recovery: RefCell<super::recovery::Recovery>,
    pub(super) rebuild: RefCell<resident::Rebuild>,
    pub(super) application_written: Cell<bool>,
    pub(super) retiring: RefCell<Vec<Rc<super::retirement::Retirement>>>,
    pub indicator: RefCell<Box<Indicator>>,
    pub(super) word_popup_revision: Cell<u64>,
    pub(super) word_popup: RefCell<Option<Box<crate::word_popup::Popup>>>,
    pub(super) word_revision: Cell<u64>,
    pub(super) word_request: RefCell<Option<super::add_word::Request>>,
    pub(super) word_lookup: RefCell<Option<crate::selection_text::Lookup>>,
    pub(super) word_notice: RefCell<Option<crate::selection_notice::Notice>>,
    pub(super) word_selection: RefCell<Option<super::add_word::Selection>>,
    pub(super) focus_handoff: RefCell<Option<super::focus_handoff::Pending>>,
    pub(super) ctrl_gesture: RefCell<super::add_word::Gesture>,
    pub(super) rerank_ticket: Cell<u64>,
    pub(super) rerank_wait: Cell<Option<(u64, std::time::Instant)>>,
    pub(super) prediction_ticket: Cell<u64>,
    pub(super) prediction_wait: Cell<Option<super::prediction::Waiting>>,
    watcher_context: RefCell<Option<Box<std::rc::Weak<Data>>>>,
    owner: Cell<*mut c_void>,
    _count: Count,
}
#[implement(
    ITfTextInputProcessorEx,
    ITfKeyEventSink,
    ITfCompositionSink,
    ITfThreadMgrEventSink,
    ITfTextLayoutSink,
    ITfTextEditSink,
    ITfThreadFocusSink,
    ITfDisplayAttributeProvider,
    Agile = false
)]
pub(super) struct Service {
    pub(super) data: Rc<Data>,
}
pub fn new() -> ITfTextInputProcessorEx {
    let data = Rc::new(Data {
        state: RefCell::new(State::default()),
        active_word_atom: Cell::new(None),
        ending: Cell::new(false),
        editing: Cell::new(false),
        mode_revision: Cell::new(0),
        ascii_spacing_host: std::env::current_exe().ok().is_some_and(|app| {
            super::privacy::app_allows_ascii_spacing(app.file_name().and_then(|name| name.to_str()))
        }),
        ascii_spacing_continuation: Cell::new(false),
        profile_update: RefCell::new(None),
        generation: Cell::new(0),
        recovery: RefCell::new(Default::default()),
        rebuild: RefCell::new(Default::default()),
        application_written: Cell::new(false),
        retiring: RefCell::new(Vec::new()),
        indicator: RefCell::new(Box::new(Indicator::default())),
        word_popup_revision: Cell::new(0),
        word_popup: RefCell::new(None),
        word_revision: Cell::new(0),
        word_request: RefCell::new(None),
        word_lookup: RefCell::new(None),
        word_notice: RefCell::new(None),
        word_selection: RefCell::new(None),
        focus_handoff: RefCell::new(None),
        ctrl_gesture: RefCell::new(Default::default()),
        rerank_ticket: Cell::new(0),
        rerank_wait: Cell::new(None),
        prediction_ticket: Cell::new(0),
        prediction_wait: Cell::new(None),
        watcher_context: RefCell::new(None),
        owner: Cell::new(std::ptr::null_mut()),
        _count: Count::new(),
    });
    let service: ITfTextInputProcessorEx = Service { data: data.clone() }.into();
    data.owner.set(service.as_raw());
    service
}

#[implement(ITfEditSession)]
struct Edit {
    _owner: IUnknown,
    data: Rc<Data>,
    operation: RefCell<Option<Box<dyn FnOnce(u32) -> Result<()>>>>,
}
impl ITfEditSession_Impl for Edit_Impl {
    fn DoEditSession(&self, cookie: u32) -> Result<()> {
        let already_editing = self.data.editing.replace(true);
        let result = self.operation.borrow_mut().take().unwrap()(cookie);
        self.data.editing.set(already_editing);
        if let Err(e) = &result {
            super::trace(format_args!("edit session: {e}"));
        }
        result
    }
}
impl Data {
    pub fn owner(&self) -> IUnknown {
        unsafe {
            IUnknown::from_raw_borrowed(&self.owner.get())
                .unwrap()
                .clone()
        }
    }
    pub fn request(
        self: &Rc<Self>,
        context: &ITfContext,
        flags: TF_CONTEXT_EDIT_CONTEXT_FLAGS,
        operation: impl FnOnce(u32) -> Result<()> + 'static,
    ) -> Result<()> {
        self.request_status(context, flags, operation)?.ok()
    }
    pub(super) fn request_status(
        self: &Rc<Self>,
        context: &ITfContext,
        flags: TF_CONTEXT_EDIT_CONTEXT_FLAGS,
        operation: impl FnOnce(u32) -> Result<()> + 'static,
    ) -> Result<HRESULT> {
        let client = self.state.borrow().client;
        let edit: ITfEditSession = Edit {
            _owner: self.owner(),
            data: self.clone(),
            operation: RefCell::new(Some(Box::new(operation))),
        }
        .into();
        unsafe { context.RequestEditSession(client, &edit, flags) }
    }
    pub fn chinese(&self) -> bool {
        self.state
            .borrow()
            .thread
            .as_ref()
            .is_some_and(|t| unsafe { compartment(t, &GUID_COMPARTMENT_KEYBOARD_OPENCLOSE) })
    }
    // Delayed work may use the current engine only while both identities match.
    // Finishing a captured old composition deliberately uses request instead.
    pub fn request_current(
        self: &Rc<Self>,
        context: &ITfContext,
        flags: TF_CONTEXT_EDIT_CONTEXT_FLAGS,
        operation: impl FnOnce(u32) -> Result<()> + 'static,
    ) -> Result<()> {
        let generation = self.generation.get();
        let current = context.clone();
        let data = self.clone();
        self.request(context, flags, move |cookie| {
            if data.generation.get() != generation
                || data.state.borrow().context.as_ref() != Some(&current)
            {
                return Ok(());
            }
            operation(cookie)
        })
    }
    pub fn settings(&self) {
        // Resolve the current registration: old hosts may still hold a retired DLL.
        let binary = crate::installer::current_binaries().ok().flatten()
            .unwrap_or_else(|| self.state.borrow().binary.clone());
        let path = binary.join("ui/Featherkey.UI.exe");
        unsafe {
            let result = ShellExecuteW(
                None,
                w!("open"),
                PCWSTR(crate::wide(&path.to_string_lossy()).as_ptr()),
                None,
                PCWSTR(crate::wide(&path.parent().unwrap().to_string_lossy()).as_ptr()),
                SW_SHOWNORMAL,
            );
            if let Some(error) = crate::runtime_log::shell_execute_error(result.0 as isize) {
                crate::runtime_log::io("settings.launch", &error);
            }
        }
    }
    pub fn set_mode(&self, chinese: bool) -> Result<()> {
        self.ascii_spacing_continuation.set(false);
        self.diagnostic("mode.set.request",None,None,Some(chinese as i32));
        let (thread, client, width, button) = {
            let s = self.state.borrow();
            (
                s.thread.clone().ok_or(E_FAIL)?,
                s.client,
                s.full_width,
                s.button.clone(),
            )
        };
        unsafe {
            let manager: ITfCompartmentMgr = thread.cast()?;
            let value = VARIANT::from(
                (if chinese { TF_CONVERSIONMODE_NATIVE } else { 0 }
                    | if width {
                        TF_CONVERSIONMODE_FULLSHAPE
                    } else {
                        0
                    }) as i32,
            );
            manager
                .GetCompartment(&GUID_COMPARTMENT_KEYBOARD_INPUTMODE_CONVERSION)?
                .SetValue(client, &value)?;
            manager
                .GetCompartment(&GUID_COMPARTMENT_KEYBOARD_OPENCLOSE)?
                .SetValue(client, &VARIANT::from(chinese as i32))?;
        }
        if let Some(button) = button {
            mode::refresh(&button);
        }
        self.diagnostic("mode.set.completed",None,None,Some(chinese as i32));
        Ok(())
    }
    pub fn cancel(self: &Rc<Self>) -> Result<()> {
        self.diagnostic("cancel.enter",None,None,None);
        self.clear_handoff();
        self.watch_rerank(false);
        self.watch_prediction(false, false);
        let updating=self.profile_update.borrow_mut().take().is_some();
        self.close_word();
        self.generation.set(self.generation.get().wrapping_add(1));
        self.recovery.borrow_mut().clear();
        if let Some(watcher) = self.state.borrow().watcher.as_ref() {
            watcher.stop_retry();
        }
        self.mode_revision.set(self.mode_revision.get() + 1);
        unsafe {
            self.indicator.borrow_mut().hide();
        }
        let (context, composition, final_text) = {
            let mut s = self.state.borrow_mut();
            if let Some(context) = s.context.as_ref() {
                unsafe {
                    if let Ok(source) = context.cast::<ITfSource>() {
                        if s.layout_sink != TF_INVALID_COOKIE {
                            let _ = source.UnadviseSink(s.layout_sink);
                        }
                        if s.text_sink != TF_INVALID_COOKIE {
                            let _ = source.UnadviseSink(s.text_sink);
                        }
                    }
                }
            }
            s.layout_sink = TF_INVALID_COOKIE;
            s.text_sink = TF_INVALID_COOKIE;
            let final_text = if s.snapshot.preedit.is_empty() {
                String::new()
            } else if !s.pinyin.pending.is_empty() || [1, 2, 3].contains(&s.special.mode) {
                let final_text = s.snapshot.preedit.clone();
                let _ = s.engine.reset(true);
                final_text
            } else {
                s.engine
                    .reset(false)
                    .map(|o| o.commit)
                    .unwrap_or_else(|| s.snapshot.preedit.clone())
            };
            if updating || s.engine.recovery_pending() {
                s.retire_core();
            }
            let final_text = if s.full_width { crate::input::full_width(&final_text) } else { final_text };
            (s.context.clone(), s.composition.take(), final_text)
        };
        if let (Some(context), Some(composition)) = (context, composition) {
            self.retire(context, composition, final_text);
        }
        let mut s = self.state.borrow_mut();
        s.context = None;
        s.shift_tap = false;
        s.shift_used = false;
        s.shift_ascii = false;
        s.special.clear();
        s.pinyin.clear();
        s.associated.clear();
        s.association_caret = None;
        s.raw_reading.clear();
        s.spacing_prev = None;
        self.ascii_spacing_continuation.set(false);
        s.snapshot = Snapshot::default();
        if let Some(c) = s.candidates.as_ref() {
            c.data.close();
        }
        Ok(())
    }
    pub fn deactivate(self: &Rc<Self>) -> Result<()> {
        self.diagnostic("deactivate",None,None,None);
        #[cfg(feature = "rerank-timing")]
        crate::rerank_timing::flush("tip");
        self.rebuild.borrow_mut().reset();
        let cancelled=self.cancel();
        self.retire_before_deactivate();
        // Unadvising TSF and destroying the last native window can synchronously
        // call OnPopContext. Detach ownership before any external cleanup.
        let (thread,client,sinks,bar,button,candidates,watcher,observer)={
            let mut s=self.state.borrow_mut();
            let sinks=[s.thread_sink,s.focus_sink];s.thread_sink=TF_INVALID_COOKIE;s.focus_sink=TF_INVALID_COOKIE;
            let client=std::mem::replace(&mut s.client,0);
            s.park_engine();
            (s.thread.take(),client,sinks,s.bar.take(),s.button.take(),s.candidates.take(),s.watcher.take(),s.observer.take())
        };
        if let Some(thread)=thread {unsafe{
            if let Ok(keys)=thread.cast::<ITfKeystrokeMgr>(){let _=keys.UnadviseKeyEventSink(client);}
            if let Ok(source)=thread.cast::<ITfSource>(){for cookie in sinks{if cookie!=TF_INVALID_COOKIE{let _=source.UnadviseSink(cookie);}}}
        }}
        if let (Some(bar),Some(button))=(&bar,&button){unsafe{let _=bar.RemoveItem(button);}}
        if let Some(c)=candidates{c.data.release();}
        drop((watcher,observer,button,bar));
        cancelled
    }
    pub fn watch(self: &Rc<Self>, context: &ITfContext) -> Result<()> {
        self.diagnostic("watch",Some(context),None,None);
        if self.state.borrow().context.as_ref() == Some(context) {
            return Ok(());
        }
        self.cancel()?;
        let source: ITfSource = context.cast()?;
        let layout = self.owner().cast::<ITfTextLayoutSink>()?;
        let text = self.owner().cast::<ITfTextEditSink>()?;
        unsafe {
            let layout_cookie = source.AdviseSink(&ITfTextLayoutSink::IID, &layout)?;
            let mut s = self.state.borrow_mut();
            s.context = Some(context.clone());
            s.layout_sink = layout_cookie;
            let text_cookie = source.AdviseSink(&ITfTextEditSink::IID, &text)?;
            s.text_sink = text_cookie;
        }
        Ok(())
    }
    pub(super) fn candidate_action(self: &Rc<Self>, action: CandidateAction, revision: u64) -> Result<()> {
        let Some(context) = self.state.borrow().context.clone() else {
            return Ok(());
        };
        let data = self.clone();
        let current = context.clone();
        self.request_current(
            &context,
            TF_ES_READWRITE | TF_ES_ASYNCDONTCARE,
            move |cookie| {
                {
                    let s = data.state.borrow();
                    if s.snapshot.reading_hint
                        || s.candidates
                            .as_ref()
                            .is_none_or(|c| c.data.revision.get() != revision)
                    {
                        return Ok(());
                    }
                }
                data.dispatch_candidate(&current, cookie, action)
            },
        )
    }

    pub(super) fn page_at(
        self: &Rc<Self>,
        context: &ITfContext,
        cookie: u32,
        forward: bool,
    ) -> Result<()> {
        let out = {
            let mut s = self.state.borrow_mut();
            let wrap = s.prefs.flag("candidates", "wrap_pages", true);
            if s.special.mode != 0 {
                s.special.page(forward, wrap)
            } else if s.associated.active() {
                s.associated.page(forward, wrap)
            } else {
                output(s.engine.perform(crate::broker::Op::Page { forward, wrap }))?
            }
        };
        self.apply(context, cookie, out, false)
    }
    pub(super) fn step_candidate_at(
        self: &Rc<Self>,
        context: &ITfContext,
        cookie: u32,
        forward: bool,
    ) -> Result<()> {
        let out = {
            let mut s = self.state.borrow_mut();
            let kind = match s.snapshot.selected {
                None if s.snapshot.prediction => KeyKind::Tab,
                Some(selected) => {
                    let position = s.snapshot.first as usize + selected;
                    // Up at the start of an expanded list would collapse it.
                    if (forward && position + 1 >= s.snapshot.total as usize) || (!forward && position == 0) {
                        return Ok(());
                    }
                    // Prediction uses Left/Right. In a collapsed list, Down would expand it.
                    match (s.snapshot.prediction, forward, s.snapshot.columns) {
                        (true, false, _) => KeyKind::Left,
                        (true, true, _) | (false, true, 0) => KeyKind::Right,
                        (false, false, _) => KeyKind::Up,
                        (false, true, _) => KeyKind::Down,
                    }
                }
                None => return Ok(()),
            };
            let key = ShanjieKey { kind: kind as u32, ch: 0, modifiers: 0 };
            let State { special, associated, engine, prefs, .. } = &mut *s;
            if special.mode != 0 {
                special.key(key, prefs)
            } else if associated.active() {
                associated.key(key)
            } else {
                output(engine.key(key))?
            }
        };
        self.apply(context, cookie, out, false)
    }
    pub(super) fn pick_at(
        self: &Rc<Self>,
        context: &ITfContext,
        cookie: u32,
        index: u32,
    ) -> Result<()> {
        if self.state.borrow().snapshot.prediction_pending { return Ok(()); }
        let out = {
            let mut s = self.state.borrow_mut();
            if s.associated.active() {
                pick_associated(&mut s, index)?
            } else if s.special.mode != 0 {
                s.special.pick(index as usize)
            } else {
                output(s.engine.perform(crate::broker::Op::Pick(index)))?
            }
        };
        let conversion =
            !self.state.borrow().snapshot.prediction && !out.associated && !out.preedit.is_empty();
        self.apply(context, cookie, out, conversion)
    }
    pub fn apply(
        self: &Rc<Self>,
        context: &ITfContext,
        cookie: u32,
        out: Snapshot,
        selected: bool,
    ) -> Result<()> {
        self.diagnostic("apply.enter",Some(context),None,None);
        let learning_changed = self.state.borrow().snapshot.learning_unavailable != out.learning_unavailable;
        self.watch_rerank(out.rerank && !out.preedit.is_empty());
        self.watch_prediction(out.prediction_pending && !out.preedit.is_empty(), selected);
        #[cfg(feature = "rerank-timing")]
        if out.rerank && !out.preedit.is_empty() {
            let job_id = self.state.try_borrow().ok().and_then(|s| s.engine.current_rerank_job_id()).unwrap_or(0);
            crate::rerank_timing::record(
                crate::rerank_timing::ROLE_TIP,
                crate::rerank_timing::EV_KEY_PENDING,
                0,
                job_id,
                1,
                1,
                0,
                0,
            );
        }
        #[cfg(feature="input-diagnostics")]
        if crate::input_diagnostics::enabled() {
            crate::input_diagnostics::emit("apply.output",serde_json::json!({
                "handled":out.handled,"commit_utf16":out.commit.encode_utf16().count(),
                "preedit_utf16":out.preedit.encode_utf16().count(),"cursor":out.cursor}));
        }
        unsafe {
            if !out.handled && out.commit.is_empty() && out.preedit.is_empty() {
                // The application handles the key itself, so what is before the cursor is no longer known.
                self.state.borrow_mut().spacing_prev = None;
                return Ok(());
            }
            self.ascii_spacing_continuation.set(false);
            let mut composition = self.state.borrow().composition.clone();
            let range = if let Some(c) = &composition {
                c.GetRange()?
            } else {
                context
                    .cast::<ITfInsertAtSelection>()?
                    .InsertTextAtSelection(cookie, TF_IAS_QUERYONLY, &[])?
            };
            if composition.is_some() && self.state.borrow().snapshot.active_segment.is_some() {
                let _ = context.GetProperty(&GUID_PROP_ATTRIBUTE).and_then(|p| p.Clear(cookie, &range));
            }
            self.diagnostic_range("apply.initial_range",&range,cookie,0);
            let width = self.state.borrow().full_width;
            let committed = if width {
                crate::input::full_width(&out.commit)
            } else {
                out.commit.clone()
            };
            // Only the text sent to the application gains the spaces; the core's commit and learning stay as they are.
            let committed = {
                let mut s = self.state.borrow_mut();
                let committed = if s.prefs.flag("input", "cjk_spacing", false) {
                    shanjie_shell::spacing::apply(s.spacing_prev, &committed)
                } else {
                    committed
                };
                if !committed.is_empty() { s.spacing_prev = shanjie_shell::spacing::last(&committed); }
                // A key the application handles itself may move the cursor or type text.
                if !out.handled { s.spacing_prev = None; }
                committed
            };
            if !out.commit.is_empty() {
                // Commit only the final prefix. A remaining preedit gets its
                // own composition and must not be sent as committed text.
                self.diagnostic_range("write.commit.begin",&range,cookie,committed.encode_utf16().count());
                let result=range.SetText(cookie, 0, &committed.encode_utf16().collect::<Vec<_>>());
                self.diagnostic("write.commit.end",Some(context),None,Some(result.as_ref().err().map_or(0,|e|e.code().0)));
                result?;
                if let Some(c) = composition.take() {
                    self.ending.set(true);
                    let result = c.EndComposition(cookie);
                    self.ending.set(false);
                    self.state.borrow_mut().composition = None;
                    result?;
                }
                range.Collapse(cookie, TF_ANCHOR_END)?;
            }
            if !out.preedit.is_empty() {
                if composition.is_none() {
                    let sink: ITfCompositionSink = self.owner().cast()?;
                    self.diagnostic("composition.start.begin",Some(context),None,None);
                    let created = context
                        .cast::<ITfContextComposition>()?
                        .StartComposition(cookie, &range, &sink);
                    self.diagnostic("composition.start.end",Some(context),None,Some(created.as_ref().err().map_or(0,|e|e.code().0)));
                    self.state.borrow_mut().composition = Some(created?);
                }
                // Start before the first write, avoiding TSF's temporary
                // composition that otherwise commits the first character.
                let preedit = if width { crate::input::full_width(&out.preedit) } else { out.preedit.clone() };
                self.diagnostic_range("write.preedit.begin",&range,cookie,preedit.encode_utf16().count());
                let result=range.SetText(cookie, 0, &preedit.encode_utf16().collect::<Vec<_>>());
                self.diagnostic("write.preedit.end",Some(context),None,Some(result.as_ref().err().map_or(0,|e|e.code().0)));
                result?;
            } else if let Some(c) = composition {
                self.diagnostic_range("write.clear.begin",&range,cookie,0);
                range.SetText(cookie, 0, &[])?;
                self.state.borrow_mut().composition = None;
                self.ending.set(true);
                let result = c.EndComposition(cookie);
                self.ending.set(false);
                result?;
            }
            if out.preedit.is_empty() && !self.state.borrow().snapshot.preedit.is_empty() {
                self.generation.set(self.generation.get().wrapping_add(1));
            }
            // If a later caret update fails, do not repeat text already sent.
            self.application_written.set(true);
            {
                let mut s = self.state.borrow_mut();
                if out.preedit.is_empty() {
                    s.shift_ascii = false;
                }
                s.snapshot = out.clone();
            }
            if let (Some(atom), Some(segment)) = (self.active_word_atom.get(), out.active_segment) {
                let _ = super::composition_style::mark(context, cookie, &range, atom, segment);
            }
            let caret = range.Clone()?;
            caret.Collapse(cookie, TF_ANCHOR_START)?;
            let mut moved = 0;
            caret.ShiftEnd(cookie, out.cursor as i32, &mut moved, std::ptr::null())?;
            caret.Collapse(cookie, TF_ANCHOR_END)?;
            let selection = TF_SELECTION {
                range: std::mem::ManuallyDrop::new(Some(caret.clone())),
                style: TF_SELECTIONSTYLE {
                    ase: TF_AE_NONE,
                    fInterimChar: false.into(),
                },
            };
            let mut selections = [selection];
            let result = context.SetSelection(cookie, &selections);
            drop(std::mem::ManuallyDrop::take(&mut selections[0].range));
            self.diagnostic_range("selection.request",&caret,cookie,0);
            self.diagnostic("selection.result",Some(context),None,Some(result.as_ref().err().map_or(0,|e|e.code().0)));
            result?;
            self.present_candidates(context, cookie, &caret, out, selected, learning_changed)?;
            Ok(())
        }
    }
    pub(super) unsafe fn present_candidates(
        &self, context: &ITfContext, cookie: u32, caret: &ITfRange,
        out: Snapshot, selected: bool, learning_changed: bool,
    ) -> Result<()> {
        let candidates = {
            let mut s = self.state.borrow_mut();
            s.context = Some(context.clone());
            s.snapshot = out.clone();
            if !s.prefs.zhuyin_only() && s.prefs.flag("input", "associations", false)
                && selected
                && out.candidates.is_empty()
                && !out.prediction_pending
                && out.cursor != 0
                && !out.preedit.is_empty()
            {
                let before: Vec<_> = out
                    .preedit
                    .encode_utf16()
                    .take(out.cursor as usize)
                    .collect();
                let text = String::from_utf16(&before).unwrap();
                let mut chars: Vec<_> = text.chars().rev().take(2).collect();
                chars.reverse();
                let prefix = CString::new(chars.iter().collect::<String>()).unwrap();
                let mut suggestions = output(s.engine.perform(crate::broker::Op::Associate(
                    prefix.to_str().unwrap().into(),
                )))?;
                if suggestions.candidates.is_empty() && chars.len() == 2 {
                    let last = CString::new(chars[1].to_string()).unwrap();
                    suggestions =
                        output(s.engine.perform(crate::broker::Op::Associate(
                            last.to_str().unwrap().into(),
                        )))?;
                }
                s.associated.open(suggestions.candidates, out);
                s.snapshot = s.associated.view();
                s.association_caret = Some(caret.Clone()?);
            }
            s.candidates.as_ref().map(|c| c.data.clone())
        };
        if let Some(candidates) = candidates {
            if let Err(error) = candidates.update(
                context,
                cookie,
                caret,
                self.state.borrow().snapshot.clone(),
            ) {
                super::trace(format_args!("candidate UI: {error}"));
                candidates.close();
            }
        }
        if learning_changed {
            let button = self.state.borrow().button.clone();
            if let Some(button) = button { mode::refresh(&button); }
        }
        Ok(())
    }
    pub(super) fn toggle(self: &Rc<Self>, input: Option<ITfContext>, source: ModeSwitch) -> Result<()> {
        let chinese = !self.chinese();
        let (context, retained_shift) = {
            let s = self.state.borrow();
            let context = s.context.clone().filter(|_| s.composition.is_some() || !self.recovery.borrow().is_empty());
            let keyboard = s.prefs.number("input", "keyboard", 0);
            let retained_shift = source == ModeSwitch::Shift && (s.shift_ascii
                || (!chinese && s.phonetic_shift()
                    && (keyboard == 1 || keyboard == 0 && s.profile_layout == 0)
                    && !s.prefs.raw_key_mixing()
                    && !s.prefs.flag("input", "upstream_english", false)));
            (context, retained_shift)
        };
        let Some(context) = context else {
            self.clear_mode_candidates();
            self.set_mode(chinese)?;
            return self.notify_mode(input, chinese);
        };
        if retained_shift || !self.recovery.borrow().is_empty() {
            // Retained composition keys must follow the pending mode change.
            return self.dispatch_toggle(&context, source);
        }
        let current = context.clone();
        let data = self.clone();
        self.request_current(&context, TF_ES_ASYNCDONTCARE | TF_ES_READWRITE, move |cookie| {
            data.update_privacy(&current, cookie)?;
            data.toggle_in_session(&current, cookie, chinese, source)
        })
    }
    fn clear_mode_candidates(&self) {
        let mut s = self.state.borrow_mut();
        s.associated.clear();
        if let Some(c) = &s.candidates {
            c.data.close();
        }
    }
    pub(super) fn toggle_in_session(
        self: &Rc<Self>,
        context: &ITfContext,
        cookie: u32,
        chinese: bool,
        source: ModeSwitch,
    ) -> Result<()> {
        self.clear_mode_candidates();
        if self.state.borrow().composition.is_some() {
            let out = {
                let mut s = self.state.borrow_mut();
                let phonetic_shift = source == ModeSwitch::Shift && s.phonetic_shift();
                let mut out = if phonetic_shift {
                    output(s.engine.perform(crate::broker::Op::ShiftMode { to_english: !chinese }))?
                } else {
                    output(s.engine.reset(false))?
                };
                if !s.pinyin.pending.is_empty() || [1, 2, 3].contains(&s.special.mode) {
                    out.commit = s.snapshot.preedit.clone();
                }
                s.shift_ascii = phonetic_shift && !chinese && !out.preedit.is_empty();
                s.special.clear();
                s.pinyin.clear();
                s.raw_reading.clear();
                out
            };
            self.apply(context, cookie, out, false)?;
        }
        self.set_mode(chinese)?;
        if let Err(error) = self.notify_mode(Some(context.clone()), chinese) {
            super::trace(format_args!("mode indicator: {error}"));
        }
        Ok(())
    }
    pub fn notify_mode(self: &Rc<Self>, input: Option<ITfContext>, chinese: bool) -> Result<()> {
        if !self
            .state
            .borrow()
            .prefs
            .flag("appearance", "mode_indicator", true)
        {
            return Ok(());
        }
        let revision = self.mode_revision.get() + 1;
        self.mode_revision.set(revision);
        let input = input.or_else(|| unsafe {
            self.state
                .borrow()
                .thread
                .as_ref()?
                .GetFocus()
                .ok()?
                .GetTop()
                .ok()
        });
        let Some(context) = input else {
            return Ok(());
        };
        let current = context.clone();
        let data = self.clone();
        self.request(
            &context,
            TF_ES_READ | TF_ES_ASYNCDONTCARE,
            move |cookie| unsafe {
                if revision != data.mode_revision.get() || data.chinese() != chinese {
                    return Ok(());
                }
                let range = range(selection(&current, cookie)?);
                range.Collapse(cookie, TF_ANCHOR_END)?;
                let view = current.GetActiveView()?;
                let mut caret = RECT::default();
                let mut clipped = BOOL::default();
                view.GetTextExt(cookie, &range, &mut caret, &mut clipped)?;
                if clipped.as_bool() || caret == RECT::default() {
                    return Ok(());
                }
                let owner = view.GetWnd().unwrap_or_default();
                let _ = physical(owner, &mut caret);
                data.indicator.borrow_mut().show(
                    caret,
                    if owner.is_invalid() {
                        96
                    } else {
                        GetDpiForWindow(owner)
                    },
                    chinese,
                )
            },
        )
    }
    pub fn layout(self: &Rc<Self>, context: &ITfContext, code: TfLayoutCode) -> Result<()> {
        if code == TF_LC_DESTROY {
            return self.cancel();
        }
        if self.state.borrow().context.as_ref() != Some(context)
            || {
                let s = self.state.borrow();
                s.snapshot.candidates.is_empty() && s.snapshot.preedit.is_empty()
            }
        {
            return Ok(());
        }
        let data = self.clone();
        let current = context.clone();
        self.request_current(
            context,
            TF_ES_READ | TF_ES_ASYNCDONTCARE,
            move |cookie| unsafe {
                if data.state.borrow().context.as_ref() != Some(&current) {
                    return Ok(());
                }
                let range = range(selection(&current, cookie)?);
                range.Collapse(cookie, TF_ANCHOR_END)?;
                let (c, state) = {
                    let s = data.state.borrow();
                    (
                        s.candidates.as_ref().map(|c| c.data.clone()),
                        s.snapshot.clone(),
                    )
                };
                if let Some(c) = c {
                    c.update(&current, cookie, &range, state)?;
                }
                Ok(())
            },
        )
    }
    pub fn refresh(self: &Rc<Self>) -> Result<()> {
        if self.profile_update.borrow().is_some() {
            self.recovery.borrow_mut().refresh=true;
            self.wake_profile_update();
            self.schedule_retry();
            return Ok(());
        }
        if !self.recovery.borrow().is_empty() {
            self.recovery.borrow_mut().refresh = true;
            return Ok(());
        }
        let current = profile::load(&profile::path()).map_err(|_| Error::from_hresult(E_FAIL))?;
        let (applied, live) = {
            let s = self.state.borrow();
            (s.prefs.clone(), s.engine.is_open())
        };
        let rebuild = profile::REBUILD.iter().any(|(section, key)| current.get(section, key, "") != applied.get(section, key, ""));
        if rebuild && live {
            let mut live_profile = current.clone();
            for (section, key) in profile::REBUILD {
                if let Some(value) = applied.0.get(section).and_then(|values| values.get(key)) {
                    live_profile.set(section, key, value);
                } else {
                    live_profile.remove(section, key);
                }
            }
            self.rebuild.borrow_mut().request(Some(current));
            // Live options still apply to the old engine while its replacement waits.
            if live_profile.0 != applied.0 {
                self.apply_profile(live_profile, false, None)?;
            }
            return self.poll_rebuild();
        }
        self.rebuild.borrow_mut().request(None);
        self.apply_profile(current, rebuild, None)
    }
    pub(super) fn apply_profile(self: &Rc<Self>, current: Document, rebuild: bool, built: Option<(Engine, Pinyin)>) -> Result<()> {
        let old = self.state.borrow().prefs.clone();
        let mode_changed = current.get("input", "chinese", "") != old.get("input", "chinese", "");
        let width_changed =
            current.get("input", "full_width", "") != old.get("input", "full_width", "");
        if rebuild || mode_changed {
            self.cancel()?;
        }
        let prediction_changed =
            current.get("engine", "prediction", "") != old.get("engine", "prediction", "");
        let demote_changed = current.get("engine", "demote", "") != old.get("engine", "demote", "");
        let adopted = built.is_some();
        let mut retired = None;
        {
            let mut s = self.state.borrow_mut();
            s.prefs = current.clone();
            if let Some((engine, pinyin)) = built {
                retired = Some(std::mem::replace(&mut s.engine, engine));
                s.pinyin = pinyin;
                s.snapshot = Snapshot::default();
                s.raw_reading.clear();
                s.associated.clear();
                s.association_caret = None;
                if let Some(candidates) = &s.candidates { candidates.data.close(); }
            } else if rebuild {
                s.retire_core();
                s.pinyin = Pinyin::default();
            }
            if width_changed {
                s.full_width = current.flag("input", "full_width", false);
            }
            if !current.flag("input", "associations", false) && s.associated.active() {
                s.associated.clear();
                s.association_caret = None;
                s.snapshot.associated = false;
                s.snapshot.candidates.clear();
                s.snapshot.selected = None;
                if let Some(c) = &s.candidates {
                    c.data.close();
                }
            }
            crate::font::choose(current.get("appearance", "font_family", ""));
            if let Some(c) = &s.candidates {
                c.data.theme.set(current.number("appearance", "theme", 0));
                c.data.appearance.set(crate::appearance::Appearance::from_document(&current));
                c.data
                    .size
                    .set(current.number("appearance", "font_size", 18));
                c.data
                    .anchor_right
                    .set(current.get("candidates", "anchor", "right") == "right");
                c.data.reading_panel.set(current.reading_panel());
                c.data.english_hint.set(current.flag("candidates", "english_hint", true));
                c.data.vertical.set(current.vertical_candidates());
            }
        }
        if let Some(engine) = retired { resident::retire(engine); }
        if adopted { configure_prediction_notification(&mut self.state.borrow_mut())?; }
        if let Some(popup)=self.word_popup.borrow().as_ref(){let _=popup.set_appearance(current.number("appearance","theme",0),crate::appearance::Appearance::from_document(&current));}
        self.prepare_engine()?;
        if self.state.borrow().engine.is_open() && !adopted {
            let mut operations=std::collections::VecDeque::from(option_operations(&current));
            if demote_changed {operations.push_back(crate::broker::Op::Demote(current.flag("engine","demote",true)));}
            if prediction_changed {operations.push_back(crate::broker::Op::Prediction(current.flag("engine","prediction",false) || current.abbreviation()));}
            let context=self.state.borrow().context.clone();
            if prediction_changed || demote_changed {
                let mut s=self.state.borrow_mut();s.associated.clear();s.association_caret=None;
            }
            *self.profile_update.borrow_mut()=Some(super::profile_refresh::Pending::new(context,self.generation.get(),operations));
            self.retry_profile_update();
        }
        if mode_changed || width_changed {
            self.set_mode(if mode_changed {
                self.state.borrow().prefs.flag("input", "chinese", true)
            } else {
                self.chinese()
            })?;
        }
        let context = self.state.borrow().context.clone();
        if let Some(context) = context.filter(|_|self.profile_update.borrow().is_none()) {
            self.layout(&context, TF_LC_CHANGE)?;
        }
        Ok(())
    }
    pub fn restart(self: &Rc<Self>) -> Result<()> {
        self.rebuild.borrow_mut().request(None);
        self.cancel()?;
        {
            let mut s = self.state.borrow_mut();
            s.retire_core();
            s.pinyin = Pinyin::default();
        }
        resident::invalidate();
        self.refresh()
    }
    fn prepare_engine(&self) -> Result<()> {
        let mut s = self.state.borrow_mut();
        if !s.engine.is_open() {
            let config = s.core_config();
            if !s.preload.as_ref().is_some_and(|p| p.matches(&config)) {
                let next = resident::prepare(config)?;
                if let Some(previous) = s.preload.replace(next) { resident::retire(previous); }
            }
        }
        Ok(())
    }
    pub fn ensure_engine(&self) -> Result<()> {
        self.prepare_engine()?;
        let mut s = self.state.borrow_mut();
        if !s.engine.is_open() {
            // Activation already started the load. An unusually early key joins
            // that same job; it never starts another copy on the input thread.
            let (engine, pinyin) = s.preload.take().and_then(|p| p.take()).ok_or(E_FAIL)?;
            s.engine = engine;
            s.pinyin = pinyin;
            configure_options(&mut s)?;
            let demote = s.prefs.flag("engine", "demote", true);
            output(s.engine.perform(crate::broker::Op::Demote(demote)))?;
            configure_prediction_notification(&mut s)?;
        }
        Ok(())
    }
}
pub fn pick_associated(s: &mut State, index: u32) -> Result<Snapshot> {
    let text = s.associated.pick(index as usize);
    if text.associated {
        return Ok(text);
    }
    let mut out = output(s.engine.reset(false))?;
    let mut units: Vec<_> = out.commit.encode_utf16().collect();
    let at = (s.snapshot.cursor as usize).min(units.len());
    units.splice(at..at, text.commit.encode_utf16());
    out.commit = String::from_utf16(&units).unwrap();
    out.handled = true;
    s.association_caret = None;
    Ok(out)
}
pub(super) unsafe fn physical(owner: HWND, caret: &mut RECT) -> Result<()> {
    if !owner.is_invalid()
        && GetAwarenessFromDpiAwarenessContext(GetWindowDpiAwarenessContext(owner))
            != DPI_AWARENESS_PER_MONITOR_AWARE
    {
        let mut start = POINT {
            x: caret.left,
            y: caret.top,
        };
        let mut end = POINT {
            x: caret.right,
            y: caret.bottom,
        };
        LogicalToPhysicalPointForPerMonitorDPI(Some(owner), &mut start).ok()?;
        LogicalToPhysicalPointForPerMonitorDPI(Some(owner), &mut end).ok()?;
        *caret = RECT {
            left: start.x,
            top: start.y,
            right: end.x,
            bottom: end.y,
        };
    }
    Ok(())
}
fn configure_prediction_notification(s: &mut State) -> Result<()> {
    if std::env::var("SHANJIE_TEST_PROFILE").as_deref() == Ok("1")
        && std::env::var("SHANJIE_TEST_PRED_ASYNC").as_deref() == Ok("1")
    {
        if let Some(target) = s.watcher.as_ref().map(|w| w.word_target().0 as usize as u64) {
            let accepted = s.engine.perform(crate::broker::Op::PredictionNotify(target)).ok_or(E_FAIL)?.handled;
            s.watcher.as_ref().unwrap().prediction_notification(accepted);
        }
    }
    Ok(())
}
fn configure_options(s: &mut State) -> Result<()> {
    if !s.engine.is_open() {
        return Ok(());
    }
    for op in option_operations(&s.prefs) {output(s.engine.perform(op))?;}
    Ok(())
}
pub(super) fn option_operations(p:&Document) -> [crate::broker::Op;6] {
    let keyboard=p.number("input","keyboard",0);
    let zhuyin=keyboard<3;
    let upstream=zhuyin && keyboard!=2 && !p.abbreviation() && p.flag("input","upstream_english",false);
    // Keep upstream's key order and reversal guard; Windows defaults overwrite to off.
    let english=upstream as u32 | (p.flag("input","english_overwrite",false) as u32)<<1
        | (p.flag("input","english_key_order",true) as u32)<<2 | (p.flag("input","english_reversal_guard",true) as u32)<<3;
    let windows=p.get("profile","interaction","windows")=="windows";
    let mixed=p.raw_key_mixing();
    [crate::broker::Op::Options(p.input_options() | 1 << 23 | (windows as u32) << 24),
     crate::broker::Op::HalfPunct(p.half_punct_mask()),
     crate::broker::Op::English(english),
     crate::broker::Op::Mixed(mixed),
     crate::broker::Op::Tolerance(zhuyin && p.flag("input","mixed_tolerance",false)),
     crate::broker::Op::MixedEnglishWriting(mixed && p.flag("input","mixed_english_writing",true))]
}
unsafe extern "C" fn changed(context: *mut c_void, kind: u32) {
    let weak = &*(context as *const std::rc::Weak<Data>);
    if let Some(data) = weak.upgrade() {
        match kind {
            1 => {
                let _ = data.restart();
            }
            2 => data.retry_pending(),
            4 => data.open_word_popup(),
            5 => data.expire_handoff(),
            6 => { let _=data.read_word(); },
            7 => data.fallback_word(),
            8 => data.poll_word(),
            9 => data.word_closed(),
            10 => data.poll_rerank(),
            11 => { let _ = data.poll_rebuild(); }
            12 => data.poll_prediction(),
            _ => {
                let _ = data.refresh();
            }
        }
    }
}
impl ITfTextInputProcessor_Impl for Service_Impl {
    fn Activate(&self, thread: Ref<ITfThreadMgr>, client: u32) -> Result<()> {
        ITfTextInputProcessorEx_Impl::ActivateEx(self, thread, client, 0)
    }
    fn Deactivate(&self) -> Result<()> {
        self.data.deactivate()
    }
}
impl ITfTextInputProcessorEx_Impl for Service_Impl {
    fn ActivateEx(&self, thread: Ref<ITfThreadMgr>, client: u32, _: u32) -> Result<()> {
        self.data.diagnostic("activate.enter",None,None,None);
        let result = (|| unsafe {
            let thread = thread.ok()?.clone();
            if let Ok(categories) = CoCreateInstance::<_, ITfCategoryMgr>(&CLSID_TF_CategoryMgr, None, CLSCTX_INPROC_SERVER) {
                self.data.active_word_atom.set(categories.RegisterGUID(&super::composition_style::ACTIVE_WORD).ok());
            }
            let preferences =
                profile::load(&profile::path()).map_err(|_| Error::from_hresult(E_FAIL))?;
            let mut path = [0u16; 32768];
            let length = windows::Win32::System::LibraryLoader::GetModuleFileNameW(
                Some(super::module()),
                &mut path,
            );
            if length == 0 {
                return Err(E_FAIL.into());
            }
            let binary = PathBuf::from(String::from_utf16(&path[..length as usize]).unwrap())
                .parent()
                .unwrap()
                .parent()
                .unwrap()
                .to_owned();
            let mut layout = 0;
            let profiles: ITfInputProcessorProfileMgr =
                CoCreateInstance(&CLSID_TF_InputProcessorProfiles, None, CLSCTX_INPROC_SERVER)?;
            let mut active = TF_INPUTPROCESSORPROFILE::default();
            if profiles
                .GetActiveProfile(&GUID_TFCAT_TIP_KEYBOARD, &mut active)
                .is_ok()
                && active.guidProfile == GUID::from_u128(0x338145b4047a4564a0de223dc22c1ae1)
            {
                layout = 1;
            }
            {
                let mut s = self.data.state.borrow_mut();
                s.thread = Some(thread.clone());
                s.client = client;
                s.prefs = preferences.clone();
                s.binary = binary.clone();
                s.data = binary.join("data");
                s.profile_layout = layout;
                s.full_width = preferences.flag("input", "full_width", false);
                s.observer = super::modifiers::Observer::new().ok();
            }
            self.data
                .set_mode(preferences.flag("input", "chinese", true))
                .map_err(|e| {
                    crate::bridge::failure(format!("initial input compartment: {e}"));
                    e
                })?;
            crate::font::choose(preferences.get("appearance", "font_family", ""));
            let candidates = candidates::new(
                &thread,
                Rc::downgrade(&self.data),
                preferences.number("appearance", "theme", 0),
                preferences.number("appearance", "font_size", 18),
            )?;
            candidates
                .data
                .anchor_right
                .set(preferences.get("candidates", "anchor", "right") == "right");
            candidates.data.reading_panel.set(preferences.reading_panel());
            candidates.data.english_hint.set(preferences.flag("candidates", "english_hint", true));
            candidates.data.vertical.set(preferences.vertical_candidates());
            candidates.data.appearance.set(crate::appearance::Appearance::from_document(&preferences));
            self.data.state.borrow_mut().candidates = Some(candidates);
            let keys: ITfKeystrokeMgr = thread.cast()?;
            keys.AdviseKeyEventSink(client, &self.to_interface::<ITfKeyEventSink>(), true)?;
            let source: ITfSource = thread.cast()?;
            let thread_sink = source.AdviseSink(
                &ITfThreadMgrEventSink::IID,
                &self.to_interface::<ITfThreadMgrEventSink>(),
            )?;
            self.data.state.borrow_mut().thread_sink = thread_sink;
            let focus_sink = source.AdviseSink(
                &ITfThreadFocusSink::IID,
                &self.to_interface::<ITfThreadFocusSink>(),
            )?;
            {
                let mut s = self.data.state.borrow_mut();
                s.thread_sink = thread_sink;
                s.focus_sink = focus_sink;
            }
            let weak = Box::new(Rc::downgrade(&self.data));
            let watcher = ControlChannel::new(
                changed,
                (&*weak as *const std::rc::Weak<Data>).cast_mut().cast(),
            )?; // ControlChannel context is retained alongside its native window.
            self.data.state.borrow_mut().watcher = Some(watcher);
            self.data.watcher_context.replace(Some(weak));
            if let Ok(bar) = thread.cast::<ITfLangBarItemMgr>() {
                let button = mode::new(Rc::downgrade(&self.data));
                // TSF may host text input without exposing a language bar (including the unregistered harness).
                if bar.AddItem(&button).is_ok() {
                    let mut s = self.data.state.borrow_mut();
                    s.bar = Some(bar);
                    s.button = Some(button);
                }
            }
            self.data.prepare_engine()?;
            Ok(())
        })();
        if let Err(e) = &result {
            super::trace(format_args!("ActivateEx: {e}"));
            let _ = self.data.deactivate();
        }
        result
    }
}
impl ITfCompositionSink_Impl for Service_Impl {
    fn OnCompositionTerminated(&self, _: u32, ended: Ref<ITfComposition>) -> Result<()> {
        self.data.diagnostic("composition.terminated",None,None,Some((self.data.state.borrow().composition.as_ref()==ended.as_ref()) as i32));
        self.data.retirement_terminated(ended.as_ref());
        if !self.data.ending.get()
            && self.data.state.borrow().composition.as_ref() == ended.as_ref()
        {
            self.data.state.borrow_mut().composition = None;
            self.data.cancel()?;
        }
        Ok(())
    }
}
impl ITfThreadFocusSink_Impl for Service_Impl {
    fn OnSetThreadFocus(&self) -> Result<()> {
        self.data.diagnostic("thread_focus.gained",None,None,None);
        Ok(())
    }
    fn OnKillThreadFocus(&self) -> Result<()> {
        self.data.diagnostic("thread_focus.lost",None,None,None);
        self.data.cancel()
    }
}
impl ITfThreadMgrEventSink_Impl for Service_Impl {
    fn OnInitDocumentMgr(&self, _: Ref<ITfDocumentMgr>) -> Result<()> {
        Ok(())
    }
    fn OnUninitDocumentMgr(&self, _: Ref<ITfDocumentMgr>) -> Result<()> {
        Ok(())
    }
    fn OnSetFocus(
        &self,
        current: Ref<ITfDocumentMgr>,
        previous: Ref<ITfDocumentMgr>,
    ) -> Result<()> {
        self.data.diagnostic("document_focus",None,None,Some((current.as_ref()!=previous.as_ref()) as i32));
        self.data.diagnostic_focus(current.as_ref(),previous.as_ref());
        self.data.document_focus(current.as_ref(),previous.as_ref())
    }
    fn OnPushContext(&self, context: Ref<ITfContext>) -> Result<()> {
        self.data.diagnostic("context.push",context.as_ref(),None,None);
        Ok(())
    }
    fn OnPopContext(&self, context: Ref<ITfContext>) -> Result<()> {
        self.data.diagnostic("context.pop",context.as_ref(),None,None);
        if self.data.state.borrow().context.as_ref() == context.as_ref() {
            self.data.cancel()?;
        }
        if let Some(context) = context.as_ref() { self.data.forget_retirement(context); }
        Ok(())
    }
}
impl ITfTextLayoutSink_Impl for Service_Impl {
    fn OnLayoutChange(
        &self,
        context: Ref<ITfContext>,
        code: TfLayoutCode,
        _: Ref<ITfContextView>,
    ) -> Result<()> {
        if !self.data.editing.get() {
            self.data.layout(context.ok()?, code)?;
        }
        Ok(())
    }
}
impl ITfTextEditSink_Impl for Service_Impl {
    fn OnEndEdit(
        &self,
        context: Ref<ITfContext>,
        cookie: u32,
        record: Ref<ITfEditRecord>,
    ) -> Result<()> {
        self.data.diagnostic("edit.notification",context.as_ref(),None,None);
        unsafe {
            if self.data.editing.get()
                || self.data.state.borrow().context.as_ref() != context.as_ref()
            {
                return Ok(());
            }
            let record=record.ok()?;
            // Best effort: the next key checks again before it reads or learns anything.
            let ready = self.data.recovery.borrow().is_empty() && self.data.state.borrow().engine.is_open();
            if let Some(context) = context.as_ref().filter(|_| ready) { let _ = self.data.update_privacy(context, cookie); }
            let selection_changed=record.GetSelectionStatus()?.as_bool();
            self.data.diagnostic("edit.selection_changed",context.as_ref(),None,Some(selection_changed as i32));
            let word_open=self.data.word_popup.borrow().as_ref().is_some_and(|p|p.active())
                || self.data.word_selection.borrow().is_some() || self.data.word_lookup.borrow().is_some();
            let spacing_caret = selection_changed && self.data.ascii_spacing_continuation.get();
            let text_changed=(word_open || spacing_caret) && record.GetTextAndPropertyUpdates(TF_GTP_INCL_TEXT,&[]).is_ok_and(|updated| {
                let mut ranges=[None]; let mut count=0;
                updated.Next(&mut ranges,&mut count).is_ok() && count!=0
            });
            // Host typing also moves the caret, but a caret-only move ends the English run.
            if spacing_caret && !text_changed {
                self.data.ascii_spacing_continuation.set(false);
            }
            if selection_changed || text_changed { self.data.close_word(); }
            if !selection_changed { return Ok(()); }
            let context = context.ok()?;
            let selected = selection(context, cookie)?;
            let anchor = if selected.style.ase == TF_AE_START {
                TF_ANCHOR_START
            } else {
                TF_ANCHOR_END
            };
            let caret = range(selected);
            self.data.diagnostic_range("selection.host",&caret,cookie,0);
            let (composition, association) = {
                let s = self.data.state.borrow();
                (s.composition.clone(), s.association_caret.clone())
            };
            if let Some(composition) = composition {
                caret.Collapse(cookie, anchor)?;
                let range = composition.GetRange()?;
                let before = caret.CompareStart(cookie, &range, TF_ANCHOR_START)?;
                let after = caret.CompareStart(cookie, &range, TF_ANCHOR_END)?;
                if before < 0 || after > 0 {
                    return self.data.cancel();
                }
                let left = range.Clone()?;
                left.ShiftEndToRange(cookie, &caret, TF_ANCHOR_START)?;
                let size = self
                    .data
                    .state
                    .borrow()
                    .snapshot
                    .preedit
                    .encode_utf16()
                    .count();
                let mut text = vec![0u16; size];
                let mut target = 0;
                left.GetText(cookie, 0, &mut text, &mut target)?;
                let mut s = self.data.state.borrow_mut();
                if target == s.snapshot.cursor || s.special.mode != 0 || !s.pinyin.pending.is_empty() {
                    return Ok(());
                }
                if s.associated.active() {
                    s.associated.clear();
                    s.association_caret = None;
                } else if !s.snapshot.candidates.is_empty() {
                    output(s.engine.key(ShanjieKey {
                        kind: 6,
                        ch: 0,
                        modifiers: 0,
                    }))?;
                }
                let mut out = output(s.engine.key(ShanjieKey {
                    kind: 11,
                    ch: 0,
                    modifiers: 0,
                }))?;
                while out.cursor < target {
                    let next = output(s.engine.key(ShanjieKey {
                        kind: 8,
                        ch: 0,
                        modifiers: 0,
                    }))?;
                    if next.cursor <= out.cursor {
                        break;
                    }
                    out = next;
                }
                s.snapshot = out;
                if let Some(c) = &s.candidates {
                    c.data.close();
                }
            } else if let Some(association) = association {
                let start = caret.CompareStart(cookie, &association, TF_ANCHOR_START)?;
                let end = caret.CompareEnd(cookie, &association, TF_ANCHOR_END)?;
                if start != 0 || end != 0 {
                    let mut s = self.data.state.borrow_mut();
                    s.associated.clear();
                    s.association_caret = None;
                    s.snapshot = Snapshot::default();
                    if let Some(c) = &s.candidates {
                        c.data.close();
                    }
                }
            }
            Ok(())
        }
    }
}
