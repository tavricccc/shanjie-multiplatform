use super::{service::Data, Count};
use crate::{candidate::{Host, PICK_MESSAGE, SCROLL_MESSAGE}, engine::Snapshot};
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};
use windows::{
    core::*,
    Win32::{
        Foundation::*,
        UI::{TextServices::*, WindowsAndMessaging::*},
    },
};
const TF_INVALID_UIELEMENTID: u32 = u32::MAX;

#[derive(Clone, Copy)]
pub(super) enum CandidateAction {
    Pick(u32),
    Scroll { forward: bool, vertical: bool },
}

pub struct Candidates {
    interface: Cell<*mut std::ffi::c_void>,
    manager: ITfUIElementMgr,
    document: RefCell<Option<ITfDocumentMgr>>,
    pub snapshot: RefCell<Snapshot>,
    host: RefCell<Option<Box<Host>>>,
    window: Cell<HWND>,
    id: Cell<u32>,
    native: Cell<bool>,
    pub revision: Cell<u64>,
    caret: Cell<RECT>,
    pub theme: Cell<u32>,
    pub appearance: Cell<crate::appearance::Appearance>,
    pub size: Cell<u32>,
    pub anchor_right: Cell<bool>,
    pub reading_panel: Cell<bool>,
    pub english_hint: Cell<bool>,
    pub vertical: Cell<bool>,
    owner: Weak<Data>,
    view: Cell<HWND>,
    _count: Count,
}
#[implement(ITfCandidateListUIElementBehavior)]
struct Element {
    data: Rc<Candidates>,
}
pub struct Handle {
    pub data: Rc<Candidates>,
    pub _interface: ITfCandidateListUIElementBehavior,
}
pub unsafe fn new(
    thread: &ITfThreadMgr,
    owner: Weak<Data>,
    theme: u32,
    size: u32,
) -> Result<Handle> {
    let data = Rc::new(Candidates {
        interface: Cell::new(std::ptr::null_mut()),
        manager: thread.cast()?,
        document: RefCell::new(None),
        snapshot: RefCell::new(Snapshot::default()),
        host: RefCell::new(None),
        window: Cell::new(HWND::default()),
        id: Cell::new(TF_INVALID_UIELEMENTID),
        native: Cell::new(true),
        revision: Cell::new(0),
        caret: Cell::new(RECT::default()),
        theme: Cell::new(theme),
        appearance: Cell::new(crate::appearance::Appearance::default()),
        size: Cell::new(size),
        anchor_right: Cell::new(true),
        reading_panel: Cell::new(false),
        english_hint: Cell::new(true),
        vertical: Cell::new(true),
        owner,
        view: Cell::new(HWND::default()),
        _count: Count::new(),
    });
    // The interface owns data; data only keeps a borrowed raw pointer during TSF Begin/Update calls.
    let interface: ITfCandidateListUIElementBehavior = Element { data: data.clone() }.into();
    data.interface.set(interface.as_raw());
    if std::env::var_os("SHANJIE_HEADLESS").is_none() {
        let wc = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: HINSTANCE(super::module().0),
            lpszClassName: w!("ShanjieRustCandidateChannel"),
            ..Default::default()
        };
        RegisterClassW(&wc);
        let window = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            wc.lpszClassName,
            w!(""),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(wc.hInstance),
            Some(Rc::as_ptr(&data).cast()),
        )?;
        data.window.set(window);
    }
    Ok(Handle {
        data,
        _interface: interface,
    })
}
impl Candidates {
    pub fn close(&self) {
        self.revision.set(self.revision.get() + 1);
        if let Some(host) = self.host.borrow_mut().as_mut() {
            host.hide();
        }
        if self.id.get() != TF_INVALID_UIELEMENTID {
            unsafe {
                let id = self.id.replace(TF_INVALID_UIELEMENTID);
                let _ = self.manager.EndUIElement(id);
            }
        }
        self.document.borrow_mut().take();
        *self.snapshot.borrow_mut() = Snapshot::default();
    }
    pub fn release(&self) {
        self.close();
    }
    pub unsafe fn update(
        &self,
        context: &ITfContext,
        cookie: u32,
        range: &ITfRange,
        state: Snapshot,
    ) -> Result<()> {
        let state = crate::input::prediction_wait_view(state, &self.snapshot.borrow());
        let state = crate::input::panel_view(state, self.reading_panel.get(), self.english_hint.get());
        if state.candidates.is_empty() && state.preedit.is_empty() && state.english_run_utf16_len == 0 {
            self.close();
            return Ok(());
        }
        let listed = !state.candidates.is_empty();
        self.revision.set(self.revision.get() + 1);
        *self.snapshot.borrow_mut() = state;
        *self.document.borrow_mut() = Some(context.GetDocumentMgr()?);
        // Composition without candidates (reading panel on) keeps only that panel; TSF sees no candidate list.
        if !listed {
            if self.id.get() != TF_INVALID_UIELEMENTID {
                let id = self.id.replace(TF_INVALID_UIELEMENTID);
                let _ = self.manager.EndUIElement(id);
                self.native.set(true);
            }
        } else if self.id.get() == TF_INVALID_UIELEMENTID {
            let mut show = true.into();
            let raw = self.interface.get();
            let element = ITfCandidateListUIElementBehavior::from_raw_borrowed(&raw).unwrap();
            let mut id = 0;
            self.manager.BeginUIElement(element, &mut show, &mut id)?;
            self.id.set(id);
            self.native.set(show.as_bool());
        }
        if listed {
            self.manager.UpdateUIElement(self.id.get())?;
        }
        if !self.native.get() {
            self.show(false)?;
            return Ok(());
        }
        let view = context.GetActiveView()?;
        let mut rect = RECT::default();
        let mut clipped = BOOL::default();
        let extent = view.GetTextExt(cookie, range, &mut rect, &mut clipped);
        if let Err(e) = &extent {
            super::trace(format_args!("GetTextExt: {:?}", e.code()));
        }
        if extent.is_err() || rect == RECT::default() {
            // WinUI/XAML hosts often report no layout; keep the panel at the last caret or the view.
            let screen = view.GetScreenExt().unwrap_or_default();
            if self.caret.get() != RECT::default() {
                rect = self.caret.get();
            } else if screen != RECT::default() {
                rect = RECT { left: screen.left, top: screen.top, right: screen.left, bottom: screen.top };
            } else {
                self.show(false)?;
                return Ok(());
            }
        }
        let owner = view.GetWnd().unwrap_or_default();
        self.view.set(owner);
        let _ = super::service::physical(owner, &mut rect);
        self.caret.set(rect);
        let shown = self.show(true);
        if let Err(e) = &shown {
            super::trace(format_args!("show: {e}"));
        }
        shown
    }
    fn show(&self, visible: bool) -> Result<()> {
        let mut host = self.host.borrow_mut();
        // Immersive hosts only show IME windows owned by the app window (Microsoft IME
        // requirements); the owner is fixed at creation, so recreate when it changes.
        let owner = if crate::broker::app_container() {
            let view = self.view.get();
            Some(if view.is_invalid() { unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetFocus() } } else { view })
                .filter(|w| !w.is_invalid())
        } else {
            None
        };
        if owner.is_some()
            && host
                .as_ref()
                .is_some_and(|h| unsafe { GetWindow(h.window, GW_OWNER) }.ok() != owner)
        {
            *host = None;
        }
        if visible
            && self.native.get()
            && !self.window.get().is_invalid()
            && {
                let s = self.snapshot.borrow();
                !s.candidates.is_empty() || !s.preedit.is_empty()
            }
            && host.is_none()
        {
            *host = Some(Host::start(self.window.get(), owner)?);
        }
        if let Some(host) = host.as_mut() {
            host.appearance = self.appearance.get();
            host.anchor_right = self.anchor_right.get();
            host.english_hint = self.english_hint.get();
            host.publish(
                self.snapshot.borrow().clone(),
                self.theme.get(),
                self.size.get(),
                self.vertical.get(),
                self.caret.get(),
                visible && self.native.get(),
            )?;
        }
        Ok(())
    }
    fn action(&self, action: CandidateAction) -> Result<()> {
        if self.snapshot.borrow().prediction_pending { return Ok(()); }
        if let Some(owner) = self.owner.upgrade() {
            owner.candidate_action(action, self.revision.get())?;
        }
        Ok(())
    }
}
impl Drop for Candidates {
    fn drop(&mut self) {
        unsafe {
            if !self.window.get().is_invalid() {
                let _ = DestroyWindow(self.window.get());
            }
        }
    }
}
unsafe extern "system" fn procedure(window: HWND, message: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let mut p = GetWindowLongPtrW(window, GWLP_USERDATA) as *const Candidates;
    if message == WM_NCCREATE {
        p = (*(lp.0 as *const CREATESTRUCTW)).lpCreateParams.cast();
        SetWindowLongPtrW(window, GWLP_USERDATA, p as _);
    }
    if !p.is_null() && matches!(message, PICK_MESSAGE | SCROLL_MESSAGE) {
        let c = &*p;
        let action = {
            let host = c.host.borrow();
            host.as_ref().filter(|h| h.sequence == lp.0 as i32 && h.shown())
                .and_then(|h| match message {
                    PICK_MESSAGE if wp.0 < c.snapshot.borrow().candidates.len() => {
                        Some(CandidateAction::Pick(wp.0 as u32))
                    }
                    SCROLL_MESSAGE if wp.0 <= 1 && h.can_scroll() => {
                        Some(CandidateAction::Scroll { forward: wp.0 == 1, vertical: h.vertical_order() })
                    }
                    _ => None,
                })
        };
        if let Some(action) = action {
            let _ = c.action(action);
        }
        return LRESULT(0);
    }
    DefWindowProcW(window, message, wp, lp)
}
impl ITfUIElement_Impl for Element_Impl {
    fn GetDescription(&self) -> Result<BSTR> {
        Ok("善解候選".into())
    }
    fn GetGUID(&self) -> Result<GUID> {
        Ok(crate::registration::SERVICE)
    }
    fn Show(&self, value: BOOL) -> Result<()> {
        self.data.show(value.as_bool())
    }
    fn IsShown(&self) -> Result<BOOL> {
        Ok(self
            .data
            .host
            .borrow()
            .as_ref()
            .is_some_and(|h| h.shown())
            .into())
    }
}
impl ITfCandidateListUIElement_Impl for Element_Impl {
    fn GetUpdatedFlags(&self) -> Result<u32> {
        Ok(TF_CLUIE_COUNT
            | TF_CLUIE_SELECTION
            | TF_CLUIE_STRING
            | TF_CLUIE_PAGEINDEX
            | TF_CLUIE_CURRENTPAGE)
    }
    fn GetDocumentMgr(&self) -> Result<ITfDocumentMgr> {
        self.data.document.borrow().clone().ok_or(E_FAIL.into())
    }
    fn GetCount(&self) -> Result<u32> {
        Ok(self.data.snapshot.borrow().candidates.len() as u32)
    }
    fn GetSelection(&self) -> Result<u32> {
        Ok(self.data.snapshot.borrow().selected.unwrap_or(0) as u32)
    }
    fn GetString(&self, index: u32) -> Result<BSTR> {
        self.data
            .snapshot
            .borrow()
            .candidates
            .get(index as usize)
            .map(|s| s.as_str().into())
            .ok_or(E_INVALIDARG.into())
    }
    fn GetPageIndex(&self, index: *mut u32, size: u32, count: *mut u32) -> Result<()> {
        unsafe {
            let pages = self.data.snapshot.borrow().candidates.len().div_ceil(crate::input::CANDIDATE_PAGE_SIZE) as u32;
            *count = pages;
            for i in 0..pages.min(size) {
                *index.add(i as usize) = i * crate::input::CANDIDATE_PAGE_SIZE as u32;
            }
            if size < pages {
                return Err(S_FALSE.into());
            }
        }
        Ok(())
    }
    fn SetPageIndex(&self, _: *const u32, _: u32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn GetCurrentPage(&self) -> Result<u32> {
        Ok((self.data.snapshot.borrow().selected.unwrap_or(0) / crate::input::CANDIDATE_PAGE_SIZE) as u32)
    }
}
impl ITfCandidateListUIElementBehavior_Impl for Element_Impl {
    fn SetSelection(&self, index: u32) -> Result<()> {
        let mut s = self.data.snapshot.borrow_mut();
        if s.reading_hint || s.prediction_pending { return Ok(()); }
        if index as usize >= s.candidates.len() {
            return Err(E_INVALIDARG.into());
        }
        s.selected = Some(index as usize);
        drop(s);
        self.data.revision.set(self.data.revision.get() + 1);
        self.data.show(true)
    }
    fn Finalize(&self) -> Result<()> {
        let selection = self.data.snapshot.borrow().selected;
        if let Some(index) = selection {
            self.data.action(CandidateAction::Pick(index as u32))?;
        }
        Ok(())
    }
    fn Abort(&self) -> Result<()> {
        self.data.close();
        Ok(())
    }
}
