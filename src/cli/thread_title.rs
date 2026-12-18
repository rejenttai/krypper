//! One optional metadata job per admitted first submission.
//! The worker owns a prepared request, not a chat or tool authority.
use super::ChatSession;
use crate::brain::ModelDecisionSource;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;
use uuid::Uuid;

pub struct GeneratedThreadTitle {
    pub(super) thread_id: Uuid,
    pub(super) first_task_id: Uuid,
    pub(super) title: String,
}

pub struct ThreadTitleJob {
    result: Receiver<io::Result<GeneratedThreadTitle>>,
    cancelled: Arc<AtomicBool>,
}

pub(super) struct PreparedTitle {
    thread_id: Uuid,
    first_task_id: Uuid,
    request: crate::brain::PreparedTitleRequest,
}

impl PreparedTitle {
    pub(super) fn prepare(chat: &ChatSession, source: &ModelDecisionSource) -> io::Result<Self> {
        let thread_id = chat.thread_id();
        let first = &chat.session().list_tasks()[0];
        let first_task_id = first.id();
        let request = source
            .prepare_thread_title(first.description())
            .map_err(|_| io::Error::other("title request unavailable"))?;
        Ok(Self {
            thread_id,
            first_task_id,
            request,
        })
    }

    pub(super) fn start(self) -> io::Result<ThreadTitleJob> {
        let Self {
            thread_id,
            first_task_id,
            request,
        } = self;
        let (sender, result) = mpsc::sync_channel(1);
        let cancelled = Arc::new(AtomicBool::new(false));
        let worker_cancelled = Arc::clone(&cancelled);
        std::thread::Builder::new()
            .name("rejentt-thread-title".into())
            .spawn(move || {
                if worker_cancelled.load(Ordering::Acquire) {
                    return;
                }
                let generated = request()
                    .map(|title| GeneratedThreadTitle {
                        thread_id,
                        first_task_id,
                        title,
                    })
                    .map_err(|_| io::Error::other("title generation unavailable"));
                if !worker_cancelled.load(Ordering::Acquire) {
                    let _ = sender.send(generated);
                }
            })?;
        Ok(ThreadTitleJob { result, cancelled })
    }
}

impl ThreadTitleJob {
    /// Poll without blocking the renderer. Discard the job after completion.
    pub fn try_result(&self) -> io::Result<Option<GeneratedThreadTitle>> {
        match self.result.try_recv() {
            Ok(result) => result.map(Some),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => Err(io::Error::other("title worker closed")),
        }
    }
}

impl Drop for ThreadTitleJob {
    fn drop(&mut self) {
        // A blocking transport may finish later; its result cannot be applied.
        self.cancelled.store(true, Ordering::Release);
    }
}
