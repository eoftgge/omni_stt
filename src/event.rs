use thiserror::Error;

pub enum PipelineEvent {
    Connected(bool),
    Disconnected,
    Transcript(TranscriptData),
    Interim(Vec<TranscriptData>),
    Warning(String),
    /// One capture died mid-session. The others, if there are any, keep going,
    /// and it is opened again once its device is back.
    AudioLost(String),
    /// Always the last event: nothing more will be recognised until the
    /// pipeline is started again.
    Stopped(StopReason),
}

#[derive(Debug)]
pub enum StopReason {
    /// Every capture has ended. Worth starting again: a device was unplugged
    /// or the default one changed.
    AudioEnded,
    /// Starting again would most likely fail the same way: a wrong key, no
    /// balance, or every attempt to reconnect used up.
    Failed(PipelineError),
}

#[derive(Debug, Error)]
pub enum PipelineError {
    #[error("Connection closed")]
    ConnectionLost,
    #[error("Disconnected, fatal error: {0}")]
    FatalAPIError(String),
    #[error("Disconnected, recoverable error: {0}")]
    RecoverableAPIError(String),
}

impl PipelineError {
    pub fn is_reconnect(&self) -> bool {
        matches!(
            self,
            PipelineError::RecoverableAPIError(_) | PipelineError::ConnectionLost
        )
    }
}

#[derive(Debug, Clone)]
pub struct TranscriptData {
    pub text: String,
    pub speaker: Option<String>,
}
