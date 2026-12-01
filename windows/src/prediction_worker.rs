//! The prediction row has its own worker and one replaceable waiting slot.
use shanjie_core::ffi::{shanjie_pred_free, shanjie_pred_run, ShanjiePredJob};
use std::sync::{Arc, Condvar, Mutex};
pub(crate) const READY_MESSAGE: &str = "Shanjie.PredictionReady.v1";

#[derive(Clone, Copy)]
pub(crate) struct Notification { window: usize, message: u32 }
impl Notification {
    pub fn for_window(window: u64, owner: u32) -> Option<Self> {
        use windows::{core::PCWSTR, Win32::{Foundation::HWND, UI::WindowsAndMessaging::{GetWindowThreadProcessId, RegisterWindowMessageW}}};
        let mut actual = 0;
        unsafe { GetWindowThreadProcessId(HWND(window as usize as *mut _), Some(&mut actual)); }
        if actual == 0 || actual != owner { return None; }
        let message = unsafe { RegisterWindowMessageW(PCWSTR(crate::wide(READY_MESSAGE).as_ptr())) };
        (message != 0).then_some(Self { window: window as usize, message })
    }
    fn signal(self) -> bool {
        use windows::Win32::{Foundation::{HWND, LPARAM, WPARAM}, UI::WindowsAndMessaging::PostMessageW};
        unsafe { PostMessageW(Some(HWND(self.window as *mut _)), self.message, WPARAM(0), LPARAM(0)).is_ok() }
    }
}

pub(crate) struct Job(pub *mut ShanjiePredJob);
// The upstream job owns its inputs and Arc resources. Ownership moves with this wrapper.
unsafe impl Send for Job {}
impl Drop for Job {
    fn drop(&mut self) { unsafe { shanjie_pred_free(self.0) } }
}

#[cfg(any(test, feature = "input-diagnostics"))]
#[derive(Clone, Copy, Default)]
pub(crate) struct Stats {
    pub started: u64,
    pub finished: u64,
    pub failed: u64,
    pub notifications_failed: u64,
    pub dropped: u64,
    pub applied: u64,
    pub max_waiting: usize,
}

#[derive(Default)]
struct State {
    generation: u64,
    waiting: Option<(u64, Job)>,
    running: Option<u64>,
    finished: Option<(u64, Job, i32)>,
    stop: bool,
    notification: Option<Notification>,
    #[cfg(any(test, feature = "input-diagnostics"))]
    stats: Stats,
}
impl State {
    fn discard(&mut self) {
        self.generation += 1;
        #[cfg(any(test, feature = "input-diagnostics"))]
        { self.stats.dropped += self.waiting.is_some() as u64 + self.finished.is_some() as u64; }
        self.waiting = None;
        self.finished = None;
    }
}

pub(crate) struct Runner(Arc<(Mutex<State>, Condvar)>);
impl Runner {
    pub fn new() -> Option<Self> {
        let shared = Arc::new((Mutex::new(State::default()), Condvar::new()));
        let worker = shared.clone();
        std::thread::Builder::new().name("Shanjie prediction".into()).spawn(move || run(worker)).ok()?;
        Some(Self(shared))
    }
    pub fn queue(&self, job: Job) {
        let mut state = self.0.0.lock().unwrap();
        state.discard();
        state.waiting = Some((state.generation, job));
        #[cfg(any(test, feature = "input-diagnostics"))]
        { state.stats.max_waiting = 1; }
        self.0.1.notify_one();
    }
    pub fn discard(&self) { self.0.0.lock().unwrap().discard(); }
    pub fn ready(&self) -> bool { self.0.0.lock().unwrap().finished.is_some() }
    pub fn notify(&self, notification: Option<Notification>) {
        let ready = {
            let mut state = self.0.0.lock().unwrap();
            state.notification = notification;
            state.finished.is_some()
        };
        if ready {
            if let Some(target) = notification {
                if !target.signal() {
                    #[cfg(any(test, feature = "input-diagnostics"))]
                    { self.0.0.lock().unwrap().stats.notifications_failed += 1; }
                }
            }
        }
    }
    pub fn take(&self) -> Option<(Job, i32)> {
        self.0.0.lock().unwrap().finished.take().map(|(_, job, code)| (job, code))
    }
    #[cfg(feature = "input-diagnostics")]
    pub fn stats(&self) -> Stats { self.0.0.lock().unwrap().stats }
    #[cfg(any(test, feature = "input-diagnostics"))]
    pub fn applied(&self, applied: bool) {
        let mut state = self.0.0.lock().unwrap();
        if applied { state.stats.applied += 1; } else { state.stats.dropped += 1; }
    }
}
impl Drop for Runner {
    fn drop(&mut self) {
        let mut state = self.0.0.lock().unwrap();
        state.discard();
        state.stop = true;
        self.0.1.notify_one();
    }
}

fn run(shared: Arc<(Mutex<State>, Condvar)>) {
    use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_NORMAL};
    unsafe { let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_NORMAL); }
    loop {
        let (generation, job) = {
            let mut state = shared.0.lock().unwrap();
            while !state.stop && state.waiting.is_none() { state = shared.1.wait(state).unwrap(); }
            if state.stop { return; }
            let work = state.waiting.take().unwrap();
            state.running = Some(work.0);
            #[cfg(any(test, feature = "input-diagnostics"))]
            { state.stats.started += 1; }
            work
        };
        let code = unsafe { shanjie_pred_run(job.0) };
        let mut state = shared.0.lock().unwrap();
        state.running = None;
        #[cfg(any(test, feature = "input-diagnostics"))]
        { state.stats.finished += 1; state.stats.failed += (code != 0) as u64; }
        let mut notification = None;
        if !state.stop && state.generation == generation {
            state.finished = Some((generation, job, code));
            notification = state.notification;
        } else {
            #[cfg(any(test, feature = "input-diagnostics"))]
            { state.stats.dropped += 1; }
        }
        shared.1.notify_all();
        drop(state);
        if let Some(target) = notification {
            if !target.signal() {
                #[cfg(any(test, feature = "input-diagnostics"))]
                { shared.0.lock().unwrap().stats.notifications_failed += 1; }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn notifications_are_scoped_to_the_requesting_process() { unsafe {
        use windows::{core::w, Win32::UI::WindowsAndMessaging::*};
        let window = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!(""), WINDOW_STYLE(0), 0, 0, 0, 0,
            Some(HWND_MESSAGE), None, None, None).unwrap();
        let target = window.0 as usize as u64;
        assert!(Notification::for_window(target, std::process::id()).is_some());
        assert!(Notification::for_window(target, 0).is_none());
        DestroyWindow(window).unwrap();
    } }
    #[test]
    fn only_one_waiting_job_and_one_finished_result_are_retained() {
        let runner = Runner(Arc::new((Mutex::new(State::default()), Condvar::new())));
        runner.queue(Job(std::ptr::null_mut()));
        runner.queue(Job(std::ptr::null_mut()));
        let mut state = runner.0.0.lock().unwrap();
        assert!(state.waiting.is_some());
        assert_eq!(state.stats.max_waiting, 1);
        assert_eq!(state.stats.dropped, 1);
        let generation = state.generation;
        state.finished = Some((generation, Job(std::ptr::null_mut()), 0));
        drop(state);
        runner.discard();
        assert!(!runner.ready());
        assert!(runner.0.0.lock().unwrap().waiting.is_none());
    }
}
