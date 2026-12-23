use super::*;

#[tokio::test]
async fn soniox_connection_starts_a_tls_handshake() {
    use std::time::Duration;
    use tokio::io::AsyncReadExt;
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("wss://{}", listener.local_addr().unwrap());
    let receive_client_hello = async {
        let (mut socket, _) = listener.accept().await.unwrap();
        let content_type = socket.read_u8().await.unwrap();
        assert_eq!(content_type, 22, "expected a TLS handshake record");
    };

    let (result, ()) = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(SonioxConnection::connect(url), receive_client_hello)
    })
    .await
    .expect("TLS handshake did not reach the loopback listener");

    assert!(result.is_err(), "the listener closed before completing TLS");
}

fn tok(text: &str, is_final: bool, speaker: Option<&str>) -> SonioxTranscriptionToken {
    SonioxTranscriptionToken {
        text: text.to_owned(),
        is_final,
        speaker: speaker.map(str::to_owned),
        ..Default::default()
    }
}

#[derive(Debug, PartialEq)]
enum Seen {
    Final(Option<String>, String),
    Interim(Vec<(Option<String>, String)>),
}

fn seen_events(queue: &mut VecDeque<PipelineEvent>) -> Vec<Seen> {
    queue
        .drain(..)
        .filter_map(|e| match e {
            PipelineEvent::Transcript(d) => Some(Seen::Final(d.speaker, d.text)),
            PipelineEvent::Interim(v) => Some(Seen::Interim(
                v.into_iter().map(|d| (d.speaker, d.text)).collect(),
            )),
            _ => None,
        })
        .collect()
}

#[test]
fn tokens_without_a_speaker_stay_one_segment() {
    let mut q = VecDeque::new();
    push_token_events(
        vec![tok("одна ", false, None), tok("реплика", false, None)],
        &mut q,
    );

    assert_eq!(
        seen_events(&mut q),
        vec![Seen::Interim(vec![(None, "одна реплика".into())])]
    );
}

#[test]
fn interim_is_split_per_speaker_and_sent_as_one_event() {
    let mut q = VecDeque::new();
    push_token_events(
        vec![
            tok(" Нет, нет", false, Some("1")),
            tok(" Да, да", false, Some("2")),
            tok(" Нет", false, Some("1")),
        ],
        &mut q,
    );

    assert_eq!(
        seen_events(&mut q),
        vec![Seen::Interim(vec![
            (Some("1".into()), " Нет, нет".into()),
            (Some("2".into()), " Да, да".into()),
            (Some("1".into()), " Нет".into()),
        ])]
    );
}

#[test]
fn finals_go_out_before_the_interim_tail() {
    let mut q = VecDeque::new();
    push_token_events(
        vec![
            tok("Мне так проще,", true, Some("1")),
            tok(" лучше и так.", false, Some("1")),
        ],
        &mut q,
    );

    assert_eq!(
        seen_events(&mut q),
        vec![
            Seen::Final(Some("1".into()), "Мне так проще,".into()),
            Seen::Interim(vec![(Some("1".into()), " лучше и так.".into())]),
        ]
    );
}

#[test]
fn a_fully_finalised_message_still_clears_the_tail() {
    let mut q = VecDeque::new();
    push_token_events(vec![tok("всё.", true, Some("1"))], &mut q);

    assert_eq!(
        seen_events(&mut q),
        vec![
            Seen::Final(Some("1".into()), "всё.".into()),
            Seen::Interim(vec![]),
        ]
    );
}

#[test]
fn an_empty_message_emits_nothing() {
    let mut q = VecDeque::new();
    push_token_events(vec![], &mut q);
    assert!(seen_events(&mut q).is_empty());
}

#[test]
fn original_translation_tokens_are_skipped() {
    let mut original = tok("original text", false, Some("1"));
    original.translation_status = Some("original".to_owned());

    let mut q = VecDeque::new();
    push_token_events(vec![original, tok("перевод", false, Some("1"))], &mut q);

    assert_eq!(
        seen_events(&mut q),
        vec![Seen::Interim(vec![(Some("1".into()), "перевод".into())])]
    );
}

#[test]
fn a_response_without_timings_still_parses() {
    let msg: SonioxTranscriptionMessage = serde_json::from_str(r#"{"tokens":[]}"#).unwrap();
    assert!(matches!(msg, SonioxTranscriptionMessage::Response(_)));
}

#[test]
fn an_error_without_a_message_is_still_an_error() {
    let msg: SonioxTranscriptionMessage = serde_json::from_str(r#"{"error_code":503}"#).unwrap();
    assert!(matches!(msg, SonioxTranscriptionMessage::Error(_)));
}

fn api_error(json: &str) -> PipelineError {
    match serde_json::from_str(json).unwrap() {
        SonioxTranscriptionMessage::Error(e) => classify_api_error(e),
        SonioxTranscriptionMessage::Response(_) => panic!("not parsed as an error: {json}"),
    }
}

#[test]
fn reaching_the_stream_limit_reconnects() {
    let as_400 = api_error(r#"{"error_code":400,"error_message":"Audio is too long."}"#);
    let as_413 = api_error(r#"{"error_code":413,"error_message":"Maximum duration reached"}"#);

    assert!(as_400.is_reconnect());
    assert!(as_413.is_reconnect());
}

#[test]
fn a_bad_request_or_key_is_still_fatal() {
    let request = api_error(r#"{"error_code":400,"error_message":"Invalid model."}"#);
    let key = api_error(r#"{"error_code":401,"error_message":"Incorrect API key provided."}"#);

    assert!(!request.is_reconnect());
    assert!(!key.is_reconnect());
}

#[test]
fn server_trouble_and_rate_limits_are_retried() {
    for code in [429, 500, 503] {
        let err = api_error(&format!(
            r#"{{"error_code":{code},"error_message":"later"}}"#
        ));
        assert!(err.is_reconnect(), "{code} was fatal");
    }
}

#[test]
fn an_empty_balance_is_fatal_wherever_it_is_reported() {
    let response = tungstenite::http::Response::builder()
        .status(402)
        .body(None)
        .unwrap();
    let handshake = OmniSttErrors::WebSocket(tungstenite::Error::Http(response.into()));

    assert!(!classify_connect_error(handshake).is_reconnect());
    assert!(!api_error(r#"{"error_code":402,"error_message":"No balance"}"#).is_reconnect());
}

#[test]
fn the_finalized_marker_is_not_shown() {
    let mut q = VecDeque::new();
    push_token_events(
        vec![tok("конец.", true, Some("1")), tok("<fin>", true, None)],
        &mut q,
    );

    assert_eq!(
        seen_events(&mut q),
        vec![
            Seen::Final(Some("1".into()), "конец.".into()),
            Seen::Interim(vec![]),
        ]
    );
}

/// Stands in for Soniox: owes the last words until the stream is ended the way
/// it asks for, with an empty text frame.
#[tokio::test]
async fn ending_the_stream_brings_the_last_words() {
    use futures_util::{SinkExt, StreamExt};
    use std::time::Duration;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(socket).await.unwrap();
        while let Some(Ok(message)) = ws.next().await {
            if matches!(&message, Message::Text(text) if text.is_empty()) {
                break;
            }
        }
        for answer in [
            r#"{"tokens":[{"text":"last words","is_final":true}]}"#,
            r#"{"tokens":[],"finished":true}"#,
        ] {
            ws.send(Message::text(answer)).await.unwrap();
        }
    });

    let request = SonioxTranscriptionRequest::default();
    let mut session = SonioxSession::open(&url, &request).await.unwrap();
    session.send(&[0; 64]).await.unwrap();
    assert!(session.finish().await.unwrap());

    let mut words = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match session.recv_event().await.unwrap() {
                PipelineEvent::Transcript(data) => words.push(data.text),
                PipelineEvent::Disconnected => break,
                _ => {}
            }
        }
    })
    .await
    .expect("the end of the stream was not noticed");
    assert_eq!(words, ["last words"]);
}
