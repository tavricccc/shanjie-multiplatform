//! Prediction row completion, independent of semantic reranking.
use super::service::{output, range, selection, Data};
use crate::broker::Op;
use std::{rc::Rc, time::{Duration, Instant}};
use windows::Win32::UI::TextServices::*;

#[derive(Clone, Copy)]
pub(super) struct Waiting {
    ticket: u64,
    generation: u64,
    started: Instant,
    selected: bool,
}

impl Data {
    pub(super) fn watch_prediction(&self, pending: bool, selected: bool) {
        let ticket = self.prediction_ticket.get() + 1;
        let generation = self.generation.get();
        let previous = self.prediction_wait.get();
        let selected = selected || previous.is_some_and(|w| w.generation == generation && w.selected);
        self.prediction_ticket.set(ticket);
        self.prediction_wait.set(pending.then(|| Waiting { ticket, generation, started: Instant::now(), selected }));
        if let Some(watcher) = self.state.borrow().watcher.as_ref() { watcher.prediction_poll(pending); }
    }
    pub(super) fn poll_prediction(self: &Rc<Self>) {
        let waiting = self.prediction_wait.get();
        let context = self.state.borrow().context.clone();
        let Some((waiting, context)) = waiting.zip(context) else { return self.watch_prediction(false, false); };
        if waiting.generation != self.generation.get() { return; }
        if waiting.started.elapsed() >= Duration::from_secs(5) || self.ending.get() {
            self.watch_prediction(false, false);
            if let Some(candidates) = &self.state.borrow().candidates { candidates.data.close(); }
            return;
        }
        if !self.state.borrow_mut().engine.prediction_ready() { return; }
        let data = self.clone();
        let target = context.clone();
        let generation = self.generation.get();
        let result = self.request(&target, TF_ES_READWRITE | TF_ES_ASYNCDONTCARE, move |cookie| {
            if data.prediction_ticket.get() != waiting.ticket || data.generation.get() != generation
                || data.state.borrow().context.as_ref() != Some(&context)
            { return Ok(()); }
            data.update_privacy(&context, cookie)?;
            if data.prediction_ticket.get() != waiting.ticket { return Ok(()); }
            let snapshot = output(data.state.borrow_mut().engine.perform(Op::PredictionApply))?;
            let text_changed = {
                let state = data.state.borrow();
                state.snapshot.preedit != snapshot.preedit || state.snapshot.cursor != snapshot.cursor
                    || state.snapshot.active_segment != snapshot.active_segment || !snapshot.commit.is_empty()
            };
            if text_changed { return data.apply(&context, cookie, snapshot, waiting.selected); }
            let health_changed = data.state.borrow().snapshot.learning_unavailable != snapshot.learning_unavailable;
            data.watch_prediction(snapshot.prediction_pending && !snapshot.preedit.is_empty(), waiting.selected);
            let caret = unsafe { range(selection(&context, cookie)?) };
            unsafe { data.present_candidates(&context, cookie, &caret, snapshot, waiting.selected, health_changed) }
        });
        if result.is_err() && self.prediction_ticket.get() == waiting.ticket {
            let retry = {
                let mut state = self.state.borrow_mut();
                state.engine.failure() == Some(crate::engine::Failure::Busy)
                    || (state.engine.recovery_pending() && state.engine.prediction_ready())
            };
            // Keep the original deadline for a busy lock or a recoverable row-only reply.
            if !retry { self.watch_prediction(false, false); }
        }
    }
}
