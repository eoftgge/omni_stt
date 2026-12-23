use crate::event::PipelineError;

pub enum StreamAction {
    Reconnect {
        transcribed: bool,
    },
    Idle,
    /// The audio channel is closed, there is nothing left to recognise.
    AudioEnded,
    Fail(PipelineError),
}
