use crate::MAX_PROCESS_OUTPUT_CHUNK_BYTES;
use serde::{Deserialize, Serialize};
use std::io;
use std::ops::ControlFlow;
use uuid::Uuid;

/// Identifies the payload pipe that produced a process-output chunk.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProcessOutputStream {
    Stdout,
    Stderr,
}

/// Receives one bounded process-output chunk synchronously while a run is supervised.
///
/// Returning `Break(())` or panicking stops further output delivery and asks
/// the supervisor to cancel the process. The callback runs inline with pipe
/// draining: a slow observer applies backpressure, and the runner does not
/// enqueue or retain additional output for it.
pub trait ProcessOutputObserver {
    fn on_output(&mut self, chunk: ProcessOutputChunk<'_>) -> ControlFlow<()>;
}

/// Correlation and payload for one observed process-output chunk.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProcessOutputChunk<'a> {
    pub run_id: Uuid,
    pub sequence: u64,
    pub stream: ProcessOutputStream,
    pub bytes: &'a [u8],
}

/// Assigns sequence numbers and synchronously dispatches output for one run.
pub struct ProcessOutputDelivery<'a> {
    run_id: Uuid,
    next_sequence: u64,
    observer: Option<&'a mut dyn ProcessOutputObserver>,
    stopped: bool,
    observer_panicked: bool,
}

impl<'a> ProcessOutputDelivery<'a> {
    pub fn new(run_id: Uuid, observer: Option<&'a mut dyn ProcessOutputObserver>) -> Self {
        Self {
            run_id,
            next_sequence: 0,
            observer,
            stopped: false,
            observer_panicked: false,
        }
    }

    /// Reports whether a callback panicked while a chunk was being delivered.
    pub fn observer_panicked(&self) -> bool {
        self.observer_panicked
    }

    /// Delivers the next chunk inline and returns `Break` from a rejecting observer.
    pub fn deliver(
        &mut self,
        stream: ProcessOutputStream,
        bytes: &[u8],
    ) -> io::Result<ControlFlow<()>> {
        if bytes.len() > MAX_PROCESS_OUTPUT_CHUNK_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "process output chunk exceeds the fixed maximum",
            ));
        }
        if self.stopped {
            return Ok(ControlFlow::Break(()));
        }
        let Some(observer) = self.observer.as_deref_mut() else {
            return Ok(ControlFlow::Continue(()));
        };
        self.next_sequence = self
            .next_sequence
            .checked_add(1)
            .ok_or_else(|| io::Error::other("process output sequence exhausted"))?;
        let chunk = ProcessOutputChunk {
            run_id: self.run_id,
            sequence: self.next_sequence,
            stream,
            bytes,
        };
        let result = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            observer.on_output(chunk)
        })) {
            Ok(result) => result,
            Err(_) => {
                self.observer_panicked = true;
                self.stopped = true;
                self.observer = None;
                return Err(io::Error::other("process output observer panicked"));
            }
        };
        if result.is_break() {
            self.stopped = true;
            self.observer = None;
        }
        Ok(result)
    }
}

pub(crate) struct DiscardProcessOutputObserver;

impl ProcessOutputObserver for DiscardProcessOutputObserver {
    fn on_output(&mut self, _chunk: ProcessOutputChunk<'_>) -> ControlFlow<()> {
        ControlFlow::Continue(())
    }
}

impl<F> ProcessOutputObserver for F
where
    F: FnMut(Uuid, u64, ProcessOutputStream, &[u8]) -> ControlFlow<()>,
{
    fn on_output(&mut self, chunk: ProcessOutputChunk<'_>) -> ControlFlow<()> {
        self(chunk.run_id, chunk.sequence, chunk.stream, chunk.bytes)
    }
}
