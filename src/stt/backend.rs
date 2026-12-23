use crate::event::{PipelineError, PipelineEvent};
use async_trait::async_trait;
use std::time::Duration;

#[async_trait]
pub trait SttBackend: Send + Sync {
    async fn connect(&self) -> Result<Box<dyn SttSession>, PipelineError>;
}

#[async_trait]
pub trait SttSession: Send {
    async fn send(&mut self, audio: &[u8]) -> Result<(), PipelineError>;
    async fn recv_event(&mut self) -> Result<PipelineEvent, PipelineError>;
    async fn keepalive(&mut self) -> Result<(), PipelineError> {
        Ok(())
    }

    /// The speaker has gone quiet and no audio follows for now: settle whatever
    /// is still interim. A provider that never hears silence cannot tell on its
    /// own that the phrase is over.
    async fn finalize(&mut self) -> Result<(), PipelineError> {
        Ok(())
    }

    /// No more audio will come: ask for whatever has not been recognised yet.
    /// True when there is something to wait for. It arrives as usual, and
    /// `Disconnected` or an error marks the end of it.
    async fn finish(&mut self) -> Result<bool, PipelineError> {
        Ok(false)
    }

    fn idle_timeout(&self) -> Option<Duration> {
        None
    }
}
