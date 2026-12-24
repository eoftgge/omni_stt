use crate::audio::feeder::Feeder;
use crate::event::PipelineEvent;
use tokio::sync::mpsc::Sender;

pub struct AppCapture;

impl AppCapture {
    pub fn open(_: String, _: Feeder, _: Sender<PipelineEvent>) -> Self {
        Self
    }

    pub fn play(&self) {}
}

pub fn is_supported() -> bool {
    false
}

pub fn playing() -> Vec<String> {
    Vec::new()
}
