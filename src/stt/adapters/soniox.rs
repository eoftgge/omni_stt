pub mod connection;
pub mod request;
pub mod session;
pub mod types;

#[cfg(test)]
mod tests;

use async_trait::async_trait;
use std::collections::VecDeque;
use tungstenite::{Bytes, Message};

use crate::errors::OmniSttErrors;
use crate::event::{PipelineError, PipelineEvent, TranscriptData};
use crate::stt::adapters::soniox::types::{
    SonioxTranscriptionError, SonioxTranscriptionResponse, SonioxTranscriptionToken,
};
use crate::stt::prelude::{SttBackend, SttSession};
use connection::SonioxConnection;
use session::{SonioxSessionReader, SonioxSessionWriter};
use types::{SonioxTranscriptionMessage, SonioxTranscriptionRequest};

const ERROR_CODES_RECONNECT: &[usize] = &[408, 413, 429, 500, 502, 503];
/// Soniox ends every stream after 300 minutes and expects a new one. That is
/// documented as a 413, but also as a 400 with this text, and any other 400
/// means the request itself is wrong and must not be retried.
const STREAM_TOO_LONG: &str = "Audio is too long";
const URL: &str = "wss://stt-rt.soniox.com/transcribe-websocket";
const MODEL: &str = "stt-rt-v6";
const FINALIZE: &str = r#"{"type":"finalize"}"#;
/// Comes back as a token once `FINALIZE` is done. Not something anyone said.
const FINALIZED_MARKER: &str = "<fin>";
/// Ends the stream. It has to be a text frame: an empty binary one is just
/// audio of no length.
const END_OF_STREAM: &str = "";
const READ_TIMEOUT: std::time::Duration = std::time::Duration::from_mins(1);
const IDLE_CLOSE: std::time::Duration = std::time::Duration::from_secs(15);

fn classify_connect_error(err: OmniSttErrors) -> PipelineError {
    match err {
        OmniSttErrors::WebSocket(tungstenite::Error::Http(resp))
            if matches!(resp.status().as_u16(), 400..=403) =>
        {
            PipelineError::FatalAPIError(format!("Handshake rejected: {}", resp.status()))
        }
        other => PipelineError::RecoverableAPIError(other.to_string()),
    }
}

fn classify_api_error(err: SonioxTranscriptionError) -> PipelineError {
    tracing::warn!("Soniox error {}: {}", err.error_code, err.error_message);

    if ERROR_CODES_RECONNECT.contains(&err.error_code)
        || err.error_message.starts_with(STREAM_TOO_LONG)
    {
        PipelineError::RecoverableAPIError(err.error_message)
    } else {
        PipelineError::FatalAPIError(err.error_message)
    }
}

fn push_response_events(
    response: SonioxTranscriptionResponse,
    queue: &mut VecDeque<PipelineEvent>,
) {
    push_token_events(response.tokens, queue);
    // The server closes the connection right after this one.
    if response.finished == Some(true) {
        queue.push_back(PipelineEvent::Disconnected);
    }
}

fn push_token_events(tokens: Vec<SonioxTranscriptionToken>, queue: &mut VecDeque<PipelineEvent>) {
    let had_tokens = !tokens.is_empty();
    let mut final_text = String::new();
    let mut interim_text = String::new();
    let mut interims: Vec<TranscriptData> = Vec::new();
    let mut current_speaker = None;

    for token in tokens {
        if token.translation_status.as_deref() == Some("original") || token.text == FINALIZED_MARKER
        {
            continue;
        }

        let token_speaker = token.speaker.clone();

        if current_speaker.is_some() && current_speaker != token_speaker {
            flush_buffers(
                &mut final_text,
                &mut interim_text,
                &current_speaker,
                queue,
                &mut interims,
            );
        }

        current_speaker = token_speaker;
        if token.is_final {
            final_text.push_str(&token.text);
        } else {
            interim_text.push_str(&token.text);
        }
    }

    flush_buffers(
        &mut final_text,
        &mut interim_text,
        &current_speaker,
        queue,
        &mut interims,
    );

    if had_tokens {
        queue.push_back(PipelineEvent::Interim(interims));
    }
}

fn flush_buffers(
    final_text: &mut String,
    interim_text: &mut String,
    speaker: &Option<String>,
    queue: &mut VecDeque<PipelineEvent>,
    interims: &mut Vec<TranscriptData>,
) {
    if !final_text.is_empty() {
        queue.push_back(PipelineEvent::Transcript(TranscriptData {
            text: std::mem::take(final_text),
            speaker: speaker.clone(),
        }));
    }
    if !interim_text.is_empty() {
        interims.push(TranscriptData {
            text: std::mem::take(interim_text),
            speaker: speaker.clone(),
        });
    }
}

pub struct SonioxBackend {
    request: SonioxTranscriptionRequest,
}

pub struct SonioxSession {
    pub(super) writer: SonioxSessionWriter,
    pub(super) reader: SonioxSessionReader,
    pub(super) event_queue: VecDeque<PipelineEvent>,
    pub(super) deadline: tokio::time::Instant,
}

impl SonioxBackend {
    pub fn new(request: SonioxTranscriptionRequest) -> Self {
        Self { request }
    }
}

#[async_trait]
impl SttBackend for SonioxBackend {
    async fn connect(&self) -> Result<Box<dyn SttSession>, PipelineError> {
        let session = SonioxSession::open(URL, &self.request)
            .await
            .map_err(classify_connect_error)?;
        Ok(Box::new(session))
    }
}

impl SonioxSession {
    async fn open(url: &str, request: &SonioxTranscriptionRequest) -> Result<Self, OmniSttErrors> {
        let conn = SonioxConnection::connect(url).await?;
        let (writer, reader) = conn.into_session(request).await?;

        Ok(Self {
            writer,
            reader,
            event_queue: VecDeque::new(),
            deadline: tokio::time::Instant::now() + READ_TIMEOUT,
        })
    }

    async fn handle_ws_message(
        &mut self,
        msg: Message,
    ) -> Result<Option<PipelineEvent>, PipelineError> {
        match msg {
            Message::Text(txt) => self.handle_text_message(&txt),
            Message::Ping(data) => {
                let _ = self.writer.send_pong(data).await;
                Ok(None)
            }
            Message::Pong(_) => {
                tracing::debug!("Pong received");
                Ok(None)
            }
            Message::Close(_) => {
                tracing::warn!("Server sent Close frame");
                Ok(Some(PipelineEvent::Disconnected))
            }
            _ => Ok(None),
        }
    }

    fn handle_text_message(&mut self, txt: &str) -> Result<Option<PipelineEvent>, PipelineError> {
        let parsed_msg: SonioxTranscriptionMessage = match serde_json::from_str(txt) {
            Ok(msg) => msg,
            Err(e) => {
                tracing::warn!("Skipping a Soniox message that did not parse: {e}");
                return Ok(None);
            }
        };

        match parsed_msg {
            SonioxTranscriptionMessage::Response(r) => {
                push_response_events(r, &mut self.event_queue);
                Ok(self.event_queue.pop_front())
            }
            SonioxTranscriptionMessage::Error(e) => Err(classify_api_error(e)),
        }
    }
}

#[async_trait]
impl SttSession for SonioxSession {
    async fn send(&mut self, audio: &[u8]) -> Result<(), PipelineError> {
        self.writer
            .send_bytes(Bytes::copy_from_slice(audio))
            .await
            .map_err(|_| PipelineError::ConnectionLost)
    }

    async fn recv_event(&mut self) -> Result<PipelineEvent, PipelineError> {
        if let Some(event) = self.event_queue.pop_front() {
            return Ok(event);
        }

        loop {
            let msg = tokio::select! {
                res = self.reader.recv_message() => res.map_err(|e| {
                    tracing::error!("WS Error/EOF: {e}");
                    PipelineError::ConnectionLost
                })?,
                _ = tokio::time::sleep_until(self.deadline) => {
                    tracing::warn!("No frames from Soniox for {READ_TIMEOUT:?}");
                    return Err(PipelineError::ConnectionLost);
                }
            };

            self.deadline = tokio::time::Instant::now() + READ_TIMEOUT;
            if let Some(event) = self.handle_ws_message(msg).await? {
                return Ok(event);
            }
        }
    }

    async fn keepalive(&mut self) -> Result<(), PipelineError> {
        self.writer
            .send_ping()
            .await
            .map_err(|_| PipelineError::ConnectionLost)
    }

    async fn finalize(&mut self) -> Result<(), PipelineError> {
        tracing::debug!("Speech has ended, asking for final tokens");
        self.writer
            .send_text(FINALIZE)
            .await
            .map_err(|_| PipelineError::ConnectionLost)
    }

    async fn finish(&mut self) -> Result<bool, PipelineError> {
        self.writer
            .send_text(END_OF_STREAM)
            .await
            .map_err(|_| PipelineError::ConnectionLost)?;
        Ok(true)
    }

    fn idle_timeout(&self) -> Option<std::time::Duration> {
        Some(IDLE_CLOSE)
    }
}
