//! One optional metadata job per successfully saved first submission.
//! A worker never owns the chat, writes files, or executes agent tools.
use super::model_selection::{prepare_model_source_for_selection, ProviderSelection};
use super::ChatSession;
use crate::brain::{ModelProvider, OLLAMA_ADDRESS};
use crate::frontend::session_model::SessionModelRoute;
use std::io;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use uuid::Uuid;

pub struct GeneratedThreadTitle {
    pub(super) thread_id: Uuid,
    pub(super) first_task_id: Uuid,
    pub(super) title: String,
}

pub struct ThreadTitleJob {
    result: Receiver<io::Result<GeneratedThreadTitle>>,
}

impl ThreadTitleJob {
    pub(super) fn start(chat: &ChatSession, route: &SessionModelRoute) -> io::Result<Self> {
        let thread_id = chat.thread_id();
        let first = &chat.session().list_tasks()[0];
        let first_task_id = first.id();
        let prompt = first.description().to_owned();
        let route = route.clone();
        let (sender, result) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("rejentt-thread-title".into())
            .spawn(move || {
                let generated = generate(&route, &prompt).map(|title| GeneratedThreadTitle {
                    thread_id,
                    first_task_id,
                    title,
                });
                let _ = sender.send(generated);
            })?;
        Ok(Self { result })
    }

    /// Poll on the owning host without blocking the renderer. Consume a result
    /// once, then discard the job. On failure keep the first-message fallback.
    pub fn try_result(&self) -> io::Result<Option<GeneratedThreadTitle>> {
        match self.result.try_recv() {
            Ok(result) => result.map(Some),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => Err(io::Error::other("title worker closed")),
        }
    }
}

fn generate(route: &SessionModelRoute, prompt: &str) -> io::Result<String> {
    let provider = ModelProvider::parse(&route.provider)
        .ok_or_else(|| io::Error::other("title provider unavailable"))?;
    let source = prepare_model_source_for_selection(
        Some(route.model.clone()),
        Some(ProviderSelection::BuiltIn(provider)),
        1,
        OLLAMA_ADDRESS,
        true,
    )
    .map_err(|_| io::Error::other("title connection unavailable"))?
    .ok_or_else(|| io::Error::other("title model unavailable"))?;
    source
        .generate_thread_title(prompt)
        .map_err(|_| io::Error::other("title generation unavailable"))
}
