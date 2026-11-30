//! The assistant's routes from end to end, with a stand-in for OpenRouter on this PC.
//!
//! The service is the real one: the loopback router on a socket, an administrator signed in, a
//! key stored through the route. Only OpenRouter is replaced, by a small server on 127.0.0.1
//! that the state is pointed at (`shop_with_openrouter`). No test here reaches another host.

use std::collections::VecDeque;
use std::convert::Infallible;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;

use crate::local_server::assistant::access::{self, DataAccess};
use crate::local_server::assistant::{self, OPENROUTER_API, SYSTEM_PROMPT};
use crate::local_server::local_accounts;
use crate::local_server::local_auth::LOCAL_TOKEN_HEADER;
use crate::local_server::loopback_api;
use crate::local_server::state::SharedState;
use crate::local_server::test_support::{shop, shop_with_openrouter};

const KEY: &str = "sk-or-v1-abcdefghijkl";
const REFUSED_KEY: &str = "sk-or-v1-revoked-key";
const MODEL: &str = "anthropic/claude-sonnet-4.5";

/// What the stand-in answers to one chat completion call.
enum Answer {
    /// HTTP 200 and a body written in these pieces, each sent on its own.
    Stream(Vec<Vec<u8>>),
    /// A refusal instead of a stream.
    Refuse(StatusCode, String),
}

/// One call the stand-in received.
#[derive(Clone)]
struct Call {
    path: &'static str,
    authorization: String,
    body: Value,
}

#[derive(Clone, Default)]
struct StandIn {
    answers: Arc<Mutex<VecDeque<Answer>>>,
    calls: Arc<Mutex<Vec<Call>>>,
}

impl StandIn {
    fn will_answer(&self, answer: Answer) {
        self.answers.lock().unwrap().push_back(answer);
    }

    fn calls(&self) -> Vec<Call> {
        self.calls.lock().unwrap().clone()
    }

    fn record(&self, path: &'static str, headers: &HeaderMap, body: Value) {
        let authorization = headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_string();
        self.calls.lock().unwrap().push(Call { path, authorization, body });
    }
}

async fn stand_in_chat(
    State(stand_in): State<StandIn>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    stand_in.record("/chat/completions", &headers, body);
    let answer = stand_in.answers.lock().unwrap().pop_front();
    match answer.expect("the test said what the model answers") {
        Answer::Refuse(status, body) => (status, body).into_response(),
        Answer::Stream(pieces) => {
            let (tx, rx) = mpsc::channel::<Result<Bytes, Infallible>>(1);
            tokio::spawn(async move {
                for piece in pieces {
                    if tx.send(Ok(Bytes::from(piece))).await.is_err() {
                        return;
                    }
                    // Long enough for the piece to leave and be read before the next one.
                    tokio::time::sleep(Duration::from_millis(40)).await;
                }
            });
            (
                [(header::CONTENT_TYPE, "text/event-stream")],
                Body::from_stream(ReceiverStream::new(rx)),
            )
                .into_response()
        }
    }
}

async fn stand_in_models(State(stand_in): State<StandIn>, headers: HeaderMap) -> Response {
    stand_in.record("/models", &headers, Value::Null);
    let refused = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v == format!("Bearer {REFUSED_KEY}"));
    if refused {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": { "message": "User not found.", "code": 401 } })),
        )
            .into_response();
    }
    Json(json!({ "data": [
        { "id": "anthropic/claude-sonnet-4.5" },
        { "id": "openai/gpt-4o" },
        { "id": "mistralai/mistral-large" },
    ] }))
    .into_response()
}

/// Start the stand-in on a free port of this PC; returns the address the service is given in
/// place of OpenRouter's.
async fn stand_in() -> (String, StandIn) {
    let stand_in = StandIn::default();
    let app = Router::new()
        .route("/chat/completions", post(stand_in_chat))
        .route("/models", get(stand_in_models))
        .with_state(stand_in.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        // Without the delay of small writes, so that a piece is not held back with the next.
        axum::serve(listener, app).tcp_nodelay(true).await.unwrap();
    });
    (format!("http://{addr}"), stand_in)
}

/// The service as the interface reaches it: the loopback router on a socket, its token, an
/// administrator signed in.
struct Desk {
    base: String,
    token: String,
    http: reqwest::Client,
    state: SharedState,
}

impl Desk {
    async fn open(openrouter: &str) -> Self {
        let state = shop_with_openrouter(openrouter).await;
        local_accounts::setup(&state, "camille", "mot de passe", "mot de passe")
            .await
            .expect("the first administrator creates the network");
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = loopback_api(state.clone());
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        // Someone has read the notice and chosen that the model reads none of the data.
        access::store(&state.data_dir, DataAccess::Off, true).unwrap();
        Self {
            base: format!("http://{addr}"),
            token: state.local_token.clone(),
            http: reqwest::Client::new(),
            state,
        }
    }

    /// The same, with a key stored the way the settings screen stores it.
    async fn with_key(openrouter: &str) -> Self {
        let desk = Self::open(openrouter).await;
        desk.store_key(KEY).await;
        desk
    }

    fn call(&self, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        self.http
            .request(method, format!("{}{path}", self.base))
            .header(LOCAL_TOKEN_HEADER.as_str(), &self.token)
    }

    async fn store_key(&self, key: &str) {
        let res = self
            .call(reqwest::Method::PUT, "/api/assistant/credentials")
            .json(&json!({ "api_key": key }))
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), 200);
        // Beside the database of this test, never in the developer's keychain.
        assert_eq!(
            std::fs::read_to_string(self.state.data_dir.join("openrouter.key")).unwrap(),
            key
        );
    }

    async fn post_chat(&self, conversation: Option<&str>, message: &str, model: &str) -> reqwest::Response {
        self.call(reqwest::Method::POST, "/api/assistant/chat")
            .json(&json!({ "conversation_id": conversation, "message": message, "model": model }))
            .send()
            .await
            .unwrap()
    }

    /// Send a message and read the stream to its end: the events, in the order they came.
    async fn chat(&self, conversation: Option<&str>, message: &str) -> Vec<Value> {
        let res = self.post_chat(conversation, message, MODEL).await;
        assert_eq!(res.status(), 200);
        let body = res.text().await.unwrap();
        body.lines()
            .filter_map(|line| line.strip_prefix("data:"))
            .map(|data| serde_json::from_str(data.trim()).expect("an event is JSON"))
            .collect()
    }

    async fn conversation(&self, id: &str) -> Value {
        let res = self
            .call(reqwest::Method::GET, &format!("/api/assistant/conversations/{id}"))
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), 200);
        res.json().await.unwrap()
    }

    async fn conversations(&self) -> Vec<Value> {
        self.call(reqwest::Method::GET, "/api/assistant/conversations")
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap()
    }

    fn close(self) {
        let _ = std::fs::remove_dir_all(&self.state.data_dir);
    }
}

/// One line of the model's stream carrying a piece of text.
fn content(text: &str) -> String {
    format!("data: {}\n\n", json!({ "choices": [{ "delta": { "content": text } }] }))
}

/// A whole streamed answer: OpenRouter's keep-alive comment, the role, the text, the end.
fn stream_of(texts: &[&str]) -> String {
    let mut out = String::from(": OPENROUTER PROCESSING\n\n");
    out.push_str(&format!(
        "data: {}\n\n",
        json!({ "choices": [{ "delta": { "role": "assistant", "content": "" } }] })
    ));
    for text in texts {
        out.push_str(&content(text));
    }
    out.push_str("data: [DONE]\n\n");
    out
}

/// Cut a body into pieces at these byte offsets.
fn cut(body: &str, at: &[usize]) -> Vec<Vec<u8>> {
    let bytes = body.as_bytes();
    let mut pieces = Vec::new();
    let mut from = 0;
    for &to in at {
        assert!(from < to && to < bytes.len(), "cuts go forward, inside the body");
        pieces.push(bytes[from..to].to_vec());
        from = to;
    }
    pieces.push(bytes[from..].to_vec());
    pieces
}

fn kinds(events: &[Value]) -> Vec<&str> {
    events.iter().map(|e| e["type"].as_str().unwrap()).collect()
}

fn deltas(events: &[Value]) -> Vec<&str> {
    events
        .iter()
        .filter(|e| e["type"] == "delta")
        .map(|e| e["text"].as_str().unwrap())
        .collect()
}

fn stored(conversation: &Value) -> Vec<(&str, &str)> {
    conversation["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| (m["role"].as_str().unwrap(), m["content"].as_str().unwrap()))
        .collect()
}

#[tokio::test]
async fn the_app_talks_to_openrouter_and_nothing_else_changes_that() {
    let state = shop().await;
    assert_eq!(OPENROUTER_API, "https://openrouter.ai/api/v1");
    assert_eq!(state.openrouter_url, OPENROUTER_API);
    assert_eq!(
        assistant::chat_completions_url(&state.openrouter_url),
        "https://openrouter.ai/api/v1/chat/completions"
    );
    assert_eq!(
        assistant::models_url(&state.openrouter_url),
        "https://openrouter.ai/api/v1/models"
    );
    let _ = std::fs::remove_dir_all(&state.data_dir);
}

#[tokio::test]
async fn an_answer_streamed_in_pieces_arrives_whole_and_is_kept() {
    let (openrouter, model) = stand_in().await;
    let desk = Desk::with_key(&openrouter).await;

    let texts = ["Bonjour", ", la facture est ", "réglée", " — à bientôt."];
    let body = stream_of(&texts);
    // Pieces that end where the network pleases: inside the first line of text, between the two
    // bytes of the « é » of « réglée », and inside the line that ends the stream.
    let in_a_line = body.find("Bonjour").unwrap() + 3;
    let in_a_character = body.find("réglée").unwrap() + 2;
    assert!(!body.is_char_boundary(in_a_character));
    let in_the_end = body.find("[DONE]").unwrap() + 2;
    model.will_answer(Answer::Stream(cut(&body, &[in_a_line, in_a_character, in_the_end])));

    let events = desk.chat(None, "  Où en est la facture   Dupont ?  ").await;
    assert_eq!(kinds(&events), ["start", "delta", "delta", "delta", "delta", "done"]);
    assert_eq!(deltas(&events), texts);
    assert_eq!(events.last().unwrap()["title"], "Où en est la facture Dupont ?");

    let start = &events[0];
    let id = start["conversation_id"].as_str().unwrap();
    let kept = desk.conversation(id).await;
    let answer = "Bonjour, la facture est réglée — à bientôt.";
    assert_eq!(kept["title"], "Où en est la facture Dupont ?");
    assert_eq!(
        stored(&kept),
        [("user", "Où en est la facture   Dupont ?"), ("assistant", answer)]
    );
    assert_eq!(kept["messages"][0]["id"], start["user_message_id"]);
    assert_eq!(kept["messages"][1]["id"], start["assistant_message_id"]);

    let artifacts = kept["artifacts"].as_array().unwrap();
    assert_eq!(artifacts.len(), 1);
    assert_eq!(artifacts[0]["title"], "Réponse");
    assert_eq!(artifacts[0]["kind"], "markdown");
    assert_eq!(artifacts[0]["payload"]["body"], answer);
    assert_eq!(kept["active_artifact_id"], artifacts[0]["id"]);

    // What left for the model: the key, the model, the prompt of the house, the message.
    let calls = model.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].path, "/chat/completions");
    assert_eq!(calls[0].authorization, format!("Bearer {KEY}"));
    assert_eq!(calls[0].body["model"], MODEL);
    assert_eq!(calls[0].body["stream"], true);
    assert_eq!(
        calls[0].body["messages"],
        json!([
            { "role": "system", "content": SYSTEM_PROMPT },
            { "role": "user", "content": "Où en est la facture   Dupont ?" },
        ])
    );
    desk.close();
}

#[tokio::test]
async fn a_second_message_keeps_the_title_and_sends_what_was_said_before() {
    let (openrouter, model) = stand_in().await;
    let desk = Desk::with_key(&openrouter).await;

    model.will_answer(Answer::Stream(vec![stream_of(&["Trois motos ", "sont en atelier."]).into_bytes()]));
    let first = desk.chat(None, "Combien de motos en atelier ?").await;
    assert_eq!(kinds(&first), ["start", "delta", "delta", "done"]);
    let id = first[0]["conversation_id"].as_str().unwrap().to_string();

    model.will_answer(Answer::Stream(vec![stream_of(&["La Tracer de Mme Martin."]).into_bytes()]));
    let second = desk.chat(Some(&id), "Laquelle sort en premier ?").await;
    assert_eq!(kinds(&second), ["start", "delta", "done"]);
    assert_eq!(second[0]["conversation_id"], id.as_str());
    // The conversation keeps the name its first message gave it.
    assert_eq!(second.last().unwrap()["title"], "Combien de motos en atelier ?");

    let calls = model.calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(
        calls[1].body["messages"],
        json!([
            { "role": "system", "content": SYSTEM_PROMPT },
            { "role": "user", "content": "Combien de motos en atelier ?" },
            { "role": "assistant", "content": "Trois motos sont en atelier." },
            { "role": "user", "content": "Laquelle sort en premier ?" },
        ])
    );

    let kept = desk.conversation(&id).await;
    assert_eq!(kept["title"], "Combien de motos en atelier ?");
    assert_eq!(
        stored(&kept),
        [
            ("user", "Combien de motos en atelier ?"),
            ("assistant", "Trois motos sont en atelier."),
            ("user", "Laquelle sort en premier ?"),
            ("assistant", "La Tracer de Mme Martin."),
        ]
    );
    // One document per conversation: it now holds the last answer.
    let artifacts = kept["artifacts"].as_array().unwrap();
    assert_eq!(artifacts.len(), 1);
    assert_eq!(artifacts[0]["title"], "Réponse");
    assert_eq!(artifacts[0]["payload"]["body"], "La Tracer de Mme Martin.");

    let listed = desk.conversations().await;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["title"], "Combien de motos en atelier ?");
    desk.close();
}

#[tokio::test]
async fn a_key_openrouter_refuses_ends_the_answer_with_its_message() {
    let (openrouter, model) = stand_in().await;
    let desk = Desk::with_key(&openrouter).await;
    model.will_answer(Answer::Refuse(
        StatusCode::UNAUTHORIZED,
        json!({ "error": { "message": "No auth credentials found", "code": 401 } }).to_string(),
    ));

    let events = desk.chat(None, "Bonjour").await;
    assert_eq!(kinds(&events), ["start", "error"]);
    assert_eq!(events[1]["message"], "No auth credentials found");

    let kept = desk.conversation(events[0]["conversation_id"].as_str().unwrap()).await;
    assert_eq!(
        stored(&kept),
        [("user", "Bonjour"), ("assistant", "No auth credentials found")]
    );
    assert_eq!(kept["artifacts"], json!([]));
    assert_eq!(kept["active_artifact_id"], Value::Null);
    desk.close();
}

#[tokio::test]
async fn a_refusal_without_a_message_says_which_status_came_back() {
    let (openrouter, model) = stand_in().await;
    let desk = Desk::with_key(&openrouter).await;
    model.will_answer(Answer::Refuse(StatusCode::BAD_GATEWAY, "<html>Bad gateway</html>".into()));

    let events = desk.chat(None, "Bonjour").await;
    assert_eq!(kinds(&events), ["start", "error"]);
    assert_eq!(events[1]["message"], "OpenRouter a répondu HTTP 502 Bad Gateway.");
    desk.close();
}

#[tokio::test]
async fn an_error_in_the_middle_of_the_stream_leaves_no_half_answer() {
    let (openrouter, model) = stand_in().await;
    let desk = Desk::with_key(&openrouter).await;

    let mut body = String::new();
    body.push_str(&content("La marge du mois "));
    body.push_str(&content("est de "));
    body.push_str(&format!(
        "data: {}\n\n",
        json!({ "error": { "message": "Provider returned error", "code": 502 } })
    ));
    // Whatever follows the error is not part of an answer.
    body.push_str(&content("12 %."));
    body.push_str("data: [DONE]\n\n");
    let after_the_first_line = content("La marge du mois ").len();
    model.will_answer(Answer::Stream(cut(&body, &[after_the_first_line])));

    let events = desk.chat(None, "Quelle est la marge du mois ?").await;
    assert_eq!(kinds(&events), ["start", "delta", "delta", "error"]);
    assert_eq!(deltas(&events), ["La marge du mois ", "est de "]);
    assert_eq!(events[3]["message"], "Provider returned error");

    // The message says what went wrong; the cut sentence is not kept as if it were an answer,
    // and no document is made of it.
    let kept = desk.conversation(events[0]["conversation_id"].as_str().unwrap()).await;
    assert_eq!(
        stored(&kept),
        [("user", "Quelle est la marge du mois ?"), ("assistant", "Provider returned error")]
    );
    assert_eq!(kept["artifacts"], json!([]));
    assert_eq!(kept["active_artifact_id"], Value::Null);
    desk.close();
}

#[tokio::test]
async fn a_model_that_says_nothing_is_reported_as_such() {
    let (openrouter, model) = stand_in().await;
    let desk = Desk::with_key(&openrouter).await;
    model.will_answer(Answer::Stream(vec![stream_of(&[]).into_bytes()]));

    let events = desk.chat(None, "Bonjour").await;
    // The sentence arrives on screen as it is kept: no empty bubble until the next opening.
    assert_eq!(kinds(&events), ["start", "delta", "done"]);
    assert_eq!(deltas(&events), ["Le modèle n'a rien renvoyé."]);
    assert_eq!(model.calls().len(), 1, "nothing was read: nothing to ask again about");
    let kept = desk.conversation(events[0]["conversation_id"].as_str().unwrap()).await;
    assert_eq!(
        stored(&kept),
        [("user", "Bonjour"), ("assistant", "Le modèle n'a rien renvoyé.")]
    );
    desk.close();
}

#[tokio::test]
async fn what_is_refused_here_never_reaches_the_model() {
    let (openrouter, model) = stand_in().await;
    let desk = Desk::open(&openrouter).await;

    // No key yet.
    let res = desk.post_chat(None, "Bonjour", MODEL).await;
    assert_eq!(res.status(), 400);
    let body: Value = res.json().await.unwrap();
    assert_eq!(body["error"]["message"], "Aucune clé OpenRouter n'est enregistrée.");

    desk.store_key(KEY).await;
    let res = desk.post_chat(None, "   ", MODEL).await;
    assert_eq!(res.status(), 400);
    let body: Value = res.json().await.unwrap();
    assert_eq!(body["error"]["message"], "Le message est vide.");

    let res = desk.post_chat(None, "Bonjour", "claude").await;
    assert_eq!(res.status(), 400);

    let res = desk.post_chat(Some("no-such-conversation"), "Bonjour", MODEL).await;
    assert_eq!(res.status(), 404);

    // Without the service's token the route is not reached at all.
    let res = reqwest::Client::new()
        .post(format!("{}/api/assistant/chat", desk.base))
        .json(&json!({ "message": "Bonjour", "model": MODEL }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 401);

    assert!(model.calls().is_empty());
    assert!(desk.conversations().await.is_empty());
    desk.close();
}

#[tokio::test]
async fn the_connection_test_counts_the_models_or_says_the_key_is_refused() {
    let (openrouter, model) = stand_in().await;
    let desk = Desk::open(&openrouter).await;

    // Nothing to test without a key, and nothing is asked.
    let res = desk.call(reqwest::Method::POST, "/api/assistant/test").send().await.unwrap();
    assert_eq!(res.status(), 400);
    assert!(model.calls().is_empty());

    desk.store_key(KEY).await;
    let res = desk.call(reqwest::Method::POST, "/api/assistant/test").send().await.unwrap();
    assert_eq!(res.status(), 200);
    let body: Value = res.json().await.unwrap();
    assert_eq!(body, json!({ "ok": true, "model_count": 3 }));

    desk.store_key(REFUSED_KEY).await;
    let res = desk.call(reqwest::Method::POST, "/api/assistant/test").send().await.unwrap();
    assert_eq!(res.status(), 400);
    let body: Value = res.json().await.unwrap();
    assert_eq!(body["error"]["message"], "Clé OpenRouter refusée.");

    let calls = model.calls();
    assert_eq!(calls.len(), 2);
    assert!(calls.iter().all(|c| c.path == "/models"));
    assert_eq!(calls[0].authorization, format!("Bearer {KEY}"));
    assert_eq!(calls[1].authorization, format!("Bearer {REFUSED_KEY}"));
    desk.close();
}

// ---- the data tools ----------------------------------------------------------------------------

/// A streamed call of a tool, its arguments cut in two, with what it cost.
fn calling(name: &str, arguments: Value) -> Answer {
    let arguments = arguments.to_string();
    let half = (1..arguments.len()).find(|i| *i >= arguments.len() / 2 && arguments.is_char_boundary(*i)).unwrap();
    let mut body = String::new();
    for chunk in [
        json!({ "choices": [{ "delta": { "tool_calls": [
            { "index": 0, "id": format!("call-{name}"), "type": "function", "function": { "name": name, "arguments": &arguments[..half] } }
        ] } }] }),
        json!({ "choices": [{ "delta": { "tool_calls": [{ "index": 0, "function": { "arguments": &arguments[half..] } }] } }] }),
        json!({ "choices": [{ "delta": {}, "finish_reason": "tool_calls" }] }),
        json!({ "choices": [], "usage": { "cost": 0.001 } }),
    ] {
        body.push_str(&format!("data: {chunk}\n\n"));
    }
    body.push_str("data: [DONE]\n\n");
    Answer::Stream(vec![body.into_bytes()])
}

fn saying(texts: &[&str]) -> Answer {
    Answer::Stream(vec![stream_of(texts).into_bytes()])
}

/// Two customers and what they paid in October 2026.
async fn customers(desk: &Desk) {
    for sql in [
        "INSERT INTO clients (id, first_name, last_name, phone, created_at, updated_at)
         VALUES ('c-dupont', 'Jean', 'Dupont', '06 11 22 33 44', '2026-01-05', '2026-01-05')",
        "INSERT INTO clients (id, first_name, last_name, phone, created_at, updated_at)
         VALUES ('c-martin', 'Léa', 'Martin', '06 55 66 77 88', '2026-01-05', '2026-01-05')",
        "INSERT INTO payments (id, client_id, paid_at, amount_cents, method, created_at, updated_at)
         VALUES ('p1', 'c-dupont', '2026-10-02T10:00:00+00:00', 124000, 'card', '2026-10-02', '2026-10-02')",
        "INSERT INTO payments (id, client_id, paid_at, amount_cents, method, created_at, updated_at)
         VALUES ('p2', 'c-martin', '2026-10-03T10:00:00+00:00', 45000, 'cash', '2026-10-03', '2026-10-03')",
    ] {
        sqlx::query(sql).execute(&desk.state.db).await.unwrap();
    }
}

async fn allow(desk: &Desk, level: &str) {
    let res = desk
        .call(reqwest::Method::PUT, "/api/assistant/access")
        .json(&json!({ "level": level }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
    assert_eq!(res.json::<Value>().await.unwrap()["level"], level);
}

fn payers() -> Value {
    json!({
        "dataset": "payments",
        "where": [{ "field": "date", "op": "between", "value": ["2026-10-01", "2026-10-31"] }],
        "group_by": ["client"],
        "totals": [{ "fn": "sum", "field": "amount", "as": "total" }],
        "having": [{ "field": "total", "op": "gt", "value": 300 }],
        "sort": [{ "by": "total", "desc": true }],
        "limit": null,
    })
}

/// Nothing about a person is in what was sent to the model.
fn holds_no_one(body: &Value) {
    let sent = body.to_string();
    for hidden in ["Dupont", "Martin", "Jean", "Léa", "06 11", "06 55", "c-dupont", "c-martin"] {
        assert!(!sent.contains(hidden), "{hidden} was sent: {sent}");
    }
}

#[tokio::test]
async fn a_question_about_the_shop_is_answered_with_a_page_and_no_name_leaves_the_pc() {
    let (openrouter, model) = stand_in().await;
    let desk = Desk::with_key(&openrouter).await;
    customers(&desk).await;
    allow(&desk, "protected").await;

    model.will_answer(calling("query", payers()));
    model.will_answer(calling(
        "show_page",
        json!({ "title": "Clients à plus de 300 €", "blocks": [
            { "type": "kpis", "items": [
                { "label": "Clients", "source": "q1", "stat": "rows" },
                { "label": "Encaissé", "source": "q1", "stat": "total", "column": "total" },
                { "label": "Moyenne", "source": "q1", "stat": "average", "column": "total" },
            ] },
            { "type": "text", "markdown": "En tête : [client 1]." },
            { "type": "table", "source": "q1" },
        ] }),
    ));
    model.will_answer(saying(&["Deux clients, dont [cli", "ent 1] en tête."]));

    let events = desk.chat(None, "Qui a payé plus de 300 € en octobre ?").await;
    assert_eq!(kinds(&events), ["start", "step", "step", "step", "page", "step", "delta", "delta", "done"]);
    assert_eq!((events[1]["label"].as_str(), events[1]["state"].as_str()), (Some("Lecture : paiements"), Some("running")));
    assert_eq!(events[2]["state"], "done");
    assert_eq!(events[3]["label"], "Mise en page");
    assert_eq!(deltas(&events).concat(), "Deux clients, dont Dupont Jean en tête.");
    assert_eq!(events.last().unwrap()["cost_usd"], 0.002);

    // The page holds the real values, and figures the app computed.
    let page = &events[4]["page"];
    assert_eq!(page["title"], "Clients à plus de 300 €");
    let kpis: Vec<(&str, i64)> = page["blocks"][0]["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|k| (k["label"].as_str().unwrap(), k["value"].as_i64().unwrap()))
        .collect();
    assert_eq!(kpis, [("Clients", 2), ("Encaissé", 169_000), ("Moyenne", 84_500)]);
    assert_eq!(page["blocks"][1]["markdown"], "En tête : Dupont Jean.");
    assert_eq!(
        page["sources"]["q1"]["table"]["rows"],
        json!([[{ "id": "c-dupont", "label": "Dupont Jean" }, 124000], [{ "id": "c-martin", "label": "Martin Léa" }, 45000]])
    );

    let calls = model.calls();
    assert_eq!(calls.len(), 3);
    assert_eq!(calls[0].body["provider"], json!({ "data_collection": "deny" }));
    let offered: Vec<&str> = calls[0].body["tools"].as_array().unwrap().iter().map(|t| t["function"]["name"].as_str().unwrap()).collect();
    assert_eq!(offered, ["query", "show_page", "propose"]);
    calls.iter().for_each(|call| holds_no_one(&call.body));

    // The model was given the call it made, then its result.
    let messages = calls[1].body["messages"].as_array().unwrap();
    let (called, result) = (&messages[messages.len() - 2], &messages[messages.len() - 1]);
    assert_eq!(called["tool_calls"][0]["function"]["name"], "query");
    assert_eq!(result["role"], "tool");
    assert_eq!(result["tool_call_id"], "call-query");
    let result: Value = serde_json::from_str(result["content"].as_str().unwrap()).unwrap();
    assert_eq!(result["source"], "q1");
    assert_eq!(result["row_count"], 2);
    assert_eq!(result["totals"]["total"], 1690.0);
    assert_eq!(result["first_rows"], json!([["[client 1]", 1240.0], ["[client 2]", 450.0]]));

    // Kept: the real values on screen, the placeholders for the model.
    let id = events[0]["conversation_id"].as_str().unwrap();
    let kept = desk.conversation(id).await;
    assert_eq!(stored(&kept)[1], ("assistant", "Deux clients, dont Dupont Jean en tête."));
    assert_eq!(kept["artifacts"].as_array().unwrap().len(), 1, "the page, and no copy of the answer");
    assert_eq!(kept["artifacts"][0]["kind"], "page");

    // A later message goes back with placeholders, and can ask about one of them.
    model.will_answer(calling(
        "query",
        json!({ "dataset": "clients", "where": [{ "field": "client", "op": "eq", "value": "[client 2]" }], "columns": ["client", "phone"] }),
    ));
    model.will_answer(saying(&["Son numéro : [téléphone 1]."]));
    let second = desk.chat(Some(id), "Le numéro du deuxième ?").await;
    assert_eq!(deltas(&second).concat(), "Son numéro : 06 55 66 77 88.");
    let calls = model.calls();
    calls.iter().for_each(|call| holds_no_one(&call.body));
    let history = calls[3].body["messages"][2]["content"].as_str().unwrap();
    assert!(history.starts_with("Deux clients, dont [client 1] en tête.\n\n[Page affichée"), "{history}");
    assert!(history.contains("\"dataset\":\"payments\""), "{history}");

    // What was sent can be read back.
    let answer = events[0]["assistant_message_id"].as_str().unwrap();
    let sent: Value = desk
        .call(reqwest::Method::GET, &format!("/api/assistant/messages/{answer}/sent"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(sent["cost_usd"], 0.002);
    assert_eq!(sent["messages"].as_array().unwrap().len(), 6);
    holds_no_one(&sent);
    desk.close();
}

#[tokio::test]
async fn without_an_accepted_access_the_model_is_offered_nothing() {
    let (openrouter, model) = stand_in().await;
    let desk = Desk::with_key(&openrouter).await;
    customers(&desk).await;

    // Even a model that asks anyway gets nothing.
    model.will_answer(calling("query", payers()));
    let events = desk.chat(None, "Qui a payé ?").await;
    assert_eq!(kinds(&events), ["start", "delta", "done"]);
    let calls = model.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].body.get("tools"), None);
    assert_eq!(calls[0].body["messages"][0]["content"], SYSTEM_PROMPT);
    holds_no_one(&calls[0].body);
    desk.close();
}

#[tokio::test]
async fn full_access_sends_names_and_they_are_not_sent_again_once_withdrawn() {
    let (openrouter, model) = stand_in().await;
    let desk = Desk::with_key(&openrouter).await;
    customers(&desk).await;
    allow(&desk, "full").await;

    model.will_answer(calling("query", payers()));
    model.will_answer(saying(&["Dupont Jean et Martin Léa."]));
    let events = desk.chat(None, "Qui a payé plus de 300 € ?").await;
    let id = events[0]["conversation_id"].as_str().unwrap();
    assert!(model.calls()[1].body.to_string().contains("Dupont Jean"));

    allow(&desk, "protected").await;
    model.will_answer(saying(&["Bien."]));
    desk.chat(Some(id), "Merci").await;
    holds_no_one(&model.calls()[2].body);
    desk.close();
}

#[tokio::test]
async fn a_question_that_cannot_be_answered_goes_back_to_the_model() {
    let (openrouter, model) = stand_in().await;
    let desk = Desk::with_key(&openrouter).await;
    allow(&desk, "protected").await;

    model.will_answer(calling("query", json!({ "dataset": "local_accounts" })));
    model.will_answer(calling("show_page", json!({ "title": "X", "blocks": [{ "type": "table", "source": "q1" }] })));
    model.will_answer(saying(&["Je ne peux pas lire cela."]));
    let events = desk.chat(None, "Les mots de passe ?").await;

    let steps: Vec<&str> = events.iter().filter(|e| e["type"] == "step").map(|e| e["state"].as_str().unwrap()).collect();
    assert_eq!(steps, ["running", "failed", "running", "failed"]);
    assert!(!kinds(&events).contains(&"page"));
    let calls = model.calls();
    let told = |call: usize| calls[call].body["messages"].as_array().unwrap().last().unwrap()["content"].as_str().unwrap().to_string();
    assert!(told(1).contains("Jeu de données inconnu"), "{}", told(1));
    assert!(told(2).contains("Source inconnue"), "{}", told(2));
    desk.close();
}

#[tokio::test]
async fn a_model_that_never_stops_asking_is_stopped() {
    let (openrouter, model) = stand_in().await;
    let desk = Desk::with_key(&openrouter).await;
    allow(&desk, "protected").await;
    for _ in 0..12 {
        model.will_answer(calling("query", json!({ "dataset": "clients" })));
    }
    let events = desk.chat(None, "Encore").await;
    assert_eq!(kinds(&events).last(), Some(&"done"));
    assert_eq!(model.calls().len(), 8);
    assert!(deltas(&events).concat().contains("trop d'étapes"));
    desk.close();
}

#[tokio::test]
async fn a_second_message_waits_for_the_answer_still_being_made() {
    let (openrouter, model) = stand_in().await;
    let desk = Desk::with_key(&openrouter).await;
    model.will_answer(saying(&["Bonjour."]));
    let first = desk.chat(None, "Un").await;
    let id = first[0]["conversation_id"].as_str().unwrap().to_string();

    // The listener of this answer leaves at once; the answer goes on being made.
    let slow = stream_of(&["Deux ", "mots ", "lents."]);
    let at: Vec<usize> = (1..6).map(|i| i * slow.len() / 6).collect();
    model.will_answer(Answer::Stream(cut(&slow, &at)));
    model.will_answer(saying(&["Fin."]));
    drop(desk.post_chat(Some(&id), "Deux", MODEL).await);
    desk.chat(Some(&id), "Trois").await;

    let last = model.calls().last().unwrap().body["messages"].clone();
    let said: Vec<&str> = last.as_array().unwrap().iter().map(|m| m["content"].as_str().unwrap()).skip(1).collect();
    assert_eq!(said, ["Un", "Bonjour.", "Deux", "Deux mots lents.", "Trois"]);
    desk.close();
}

/// A message refused for what was chosen: the reason given.
async fn refused(desk: &Desk) -> String {
    let res = desk.post_chat(None, "Bonjour", MODEL).await;
    assert_eq!(res.status(), 409);
    res.json::<Value>().await.unwrap()["error"]["message"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn nothing_is_sent_before_someone_chose_nor_while_turned_off() {
    let (openrouter, model) = stand_in().await;
    let desk = Desk::with_key(&openrouter).await;
    std::fs::remove_file(desk.state.data_dir.join("assistant.access.json")).unwrap();

    assert!(refused(&desk).await.starts_with("Avant le premier message"));
    access::store(&desk.state.data_dir, DataAccess::Full, false).unwrap();
    assert_eq!(refused(&desk).await, "L'assistant est désactivé sur ce poste.");
    assert!(model.calls().is_empty());
    assert!(desk.conversations().await.is_empty());
    desk.close();
}

#[tokio::test]
async fn a_stopped_answer_keeps_what_was_written() {
    let (openrouter, model) = stand_in().await;
    let desk = Desk::with_key(&openrouter).await;
    let words: Vec<String> = (0..80).map(|i| format!("mot{i} ")).collect();
    let body = stream_of(&words.iter().map(String::as_str).collect::<Vec<_>>());
    let at: Vec<usize> = (1..80).map(|i| i * body.len() / 80).collect();
    model.will_answer(Answer::Stream(cut(&body, &at)));

    let mut res = desk.post_chat(None, "Raconte", MODEL).await;
    let mut heard = String::new();
    while !heard.contains("mot2 ") {
        heard.push_str(&String::from_utf8_lossy(&res.chunk().await.unwrap().unwrap()));
    }
    let id = desk.conversations().await[0]["id"].as_str().unwrap().to_string();
    let stopped = desk
        .call(reqwest::Method::POST, &format!("/api/assistant/conversations/{id}/stop"))
        .send()
        .await
        .unwrap();
    assert_eq!(stopped.status(), 204);
    while let Some(chunk) = res.chunk().await.unwrap() {
        heard.push_str(&String::from_utf8_lossy(&chunk));
    }
    assert!(heard.contains("\"type\":\"done\""), "{heard}");

    let kept = desk.conversation(&id).await;
    let answer = stored(&kept)[1].1;
    assert!(answer.starts_with("mot0 mot1 mot2 ") && answer.ends_with("(Réponse interrompue.)"), "{answer}");
    assert!(!answer.contains("mot79"));
    desk.close();
}

#[tokio::test]
async fn a_page_with_every_block_is_laid_and_its_figures_read_again_without_a_model() {
    let (openrouter, model) = stand_in().await;
    let desk = Desk::with_key(&openrouter).await;
    customers(&desk).await;
    allow(&desk, "protected").await;

    model.will_answer(calling("query", payers()));
    model.will_answer(calling(
        "show_page",
        json!({ "title": "Tout", "blocks": [
            { "type": "callout", "tone": "warning", "text": "Voir [client 1]." },
            { "type": "divider" },
            { "type": "chart", "style": "donut", "source": "q1", "label": "client", "value": "total" },
            { "type": "card", "source": "q1", "row": 1, "title": "[client 2]" },
            { "type": "links", "items": [{ "label": "Les ventes", "target": "#/sales" }, { "label": "OpenRouter", "target": "https://openrouter.ai" }] },
            { "type": "image", "logo": true },
            { "type": "question", "question": "Et ensuite ?", "choices": ["Le détail", "Rien"] },
            { "type": "columns", "columns": [
                [{ "type": "kpis", "items": [{ "label": "Encaissé", "source": "q1", "stat": "total", "column": "total" }] }],
                [{ "type": "table", "source": "q1" }],
            ] },
        ] }),
    ));
    // Refused: a link to anywhere, a chart of names.
    model.will_answer(calling("show_page", json!({ "title": "X", "blocks": [{ "type": "links", "items": [{ "label": "a", "target": "file:///C:/x" }] }] })));
    model.will_answer(calling("show_page", json!({ "title": "X", "blocks": [{ "type": "chart", "style": "bar", "source": "q1", "label": "total", "value": "client" }] })));
    model.will_answer(saying(&["Voilà."]));
    let events = desk.chat(None, "Montre tout").await;
    let steps: Vec<&str> = events.iter().filter(|e| e["type"] == "step" && e["state"] != "running").map(|e| e["state"].as_str().unwrap()).collect();
    assert_eq!(steps, ["done", "done", "failed", "failed"]);

    let shown = events.iter().find(|e| e["type"] == "page").expect("a page");
    let blocks = &shown["page"]["blocks"];
    assert_eq!(blocks[0]["text"], "Voir Dupont Jean.");
    assert_eq!(blocks[3]["title"], "Martin Léa");
    assert_eq!(blocks[7]["columns"][0][0]["items"][0]["value"], 169_000);
    model.calls().iter().for_each(|call| holds_no_one(&call.body));

    // Another payment, then « Actualiser ».
    sqlx::query(
        "INSERT INTO payments (id, client_id, paid_at, amount_cents, method, created_at, updated_at)
         VALUES ('p3', 'c-martin', '2026-10-09T10:00:00+00:00', 6000, 'cash', '2026-10-09', '2026-10-09')",
    )
    .execute(&desk.state.db)
    .await
    .unwrap();
    let asked = model.calls().len();
    let id = shown["id"].as_str().unwrap();
    let refreshed: Value = desk
        .call(reqwest::Method::POST, &format!("/api/assistant/artifacts/{id}/refresh"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(refreshed["payload"]["blocks"][7]["columns"][0][0]["items"][0]["value"], 175_000);
    assert!(refreshed["payload"]["refreshed_at"].is_string());
    assert_eq!(model.calls().len(), asked, "no model is asked");
    let conversation = events[0]["conversation_id"].as_str().unwrap();
    assert_eq!(desk.conversation(conversation).await["artifacts"][0]["payload"], refreshed["payload"]);

    let missing = desk.call(reqwest::Method::POST, "/api/assistant/artifacts/nothing/refresh").send().await.unwrap();
    assert_eq!(missing.status(), 404);
    desk.close();
}

#[tokio::test]
async fn every_row_of_an_answer_can_be_taken_for_a_file() {
    let (openrouter, model) = stand_in().await;
    let desk = Desk::with_key(&openrouter).await;
    customers(&desk).await;
    allow(&desk, "protected").await;
    model.will_answer(calling("query", payers()));
    model.will_answer(calling("show_page", json!({ "title": "Payeurs", "blocks": [{ "type": "table", "source": "q1" }] })));
    // A document of a source without documents is refused.
    model.will_answer(calling("show_page", json!({ "title": "X", "blocks": [{ "type": "document", "source": "q1" }] })));
    model.will_answer(saying(&["Voilà."]));
    let events = desk.chat(None, "Les payeurs").await;
    let id = events.iter().find(|e| e["type"] == "page").unwrap()["id"].as_str().unwrap().to_string();
    let told = model.calls()[3].body["messages"].as_array().unwrap().last().unwrap()["content"].to_string();
    assert!(told.contains("n'a pas de colonne de documents"), "{told}");

    let asked = model.calls().len();
    let get = |path: String| desk.call(reqwest::Method::GET, &path).send();
    let table: Value = get(format!("/api/assistant/artifacts/{id}/sources/q1")).await.unwrap().json().await.unwrap();
    assert_eq!(table["rows"][0][0]["label"], "Dupont Jean");
    assert_eq!(table["row_count"], 2);
    assert_eq!(model.calls().len(), asked);
    assert_eq!(get(format!("/api/assistant/artifacts/{id}/sources/q9")).await.unwrap().status(), 404);
    desk.close();
}

// ---- what the assistant may change --------------------------------------------------------------

/// Decide a proposal as the buttons of the canvas do; the page as it then reads.
async fn decide(desk: &Desk, proposal: &str, what: &str) -> (u16, Value) {
    let res = desk
        .call(reqwest::Method::POST, &format!("/api/assistant/proposals/{proposal}/{what}"))
        .send()
        .await
        .unwrap();
    (res.status().as_u16(), res.json().await.unwrap())
}

fn pages(events: &[Value]) -> Vec<&Value> {
    events.iter().filter(|e| e["type"] == "page").map(|e| &e["page"]).collect()
}

async fn count(desk: &Desk, sql: &str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(&desk.state.db).await.unwrap()
}

/// A client with a phone and notes, made the way the screen makes one.
async fn a_client(desk: &Desk) -> String {
    let res = desk
        .call(reqwest::Method::POST, "/api/clients")
        .json(&json!({ "first_name": "Jean", "last_name": "Dupont", "phone": "06 11 22 33 44", "notes": "Fidèle" }))
        .send()
        .await
        .unwrap();
    assert!(res.status().is_success());
    res.json::<Value>().await.unwrap()["id"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn a_change_is_only_proposed_until_a_person_confirms_it() {
    let (openrouter, model) = stand_in().await;
    let desk = Desk::with_key(&openrouter).await;
    let id = a_client(&desk).await;
    allow(&desk, "protected").await;

    model.will_answer(calling("query", json!({ "dataset": "clients", "columns": ["client", "phone"] })));
    model.will_answer(calling(
        "propose",
        json!({ "action": "update_client", "target": { "source": "q1", "row": 0 }, "fields": { "phone": "07 99 88 77 66" } }),
    ));
    model.will_answer(saying(&["Voici la modification à confirmer."]));
    let events = desk.chat(None, "Change son numéro en 07 99 88 77 66").await;

    let page = pages(&events)[0];
    let block = &page["blocks"][0];
    assert_eq!(block["type"], "proposal");
    assert_eq!(block["title"], "Modifier le client Dupont Jean");
    assert_eq!(block["status"], "pending");
    assert_eq!(block["changes"], json!([{ "label": "Téléphone", "before": "06 11 22 33 44", "after": "07 99 88 77 66" }]));
    // Nothing is written, and the model was told so, without the client's name.
    let phone = "SELECT COUNT(*) FROM clients WHERE phone = '07 99 88 77 66'";
    assert_eq!(count(&desk, phone).await, 0);
    let told = model.calls()[2].body["messages"].as_array().unwrap().last().unwrap()["content"].to_string();
    assert!(told.contains("rien n'est écrit"), "{told}");
    model.calls().iter().for_each(|call| assert!(!call.body.to_string().contains("Dupont")));

    // Meanwhile someone else writes the e-mail: confirming the phone must not undo it.
    sqlx::query("UPDATE clients SET email = 'jean@example.fr'").execute(&desk.state.db).await.unwrap();
    let changes = "SELECT COUNT(*) FROM change_log WHERE entity_type = 'client' AND op = 'update'";
    let before = count(&desk, changes).await;
    let proposal = block["id"].as_str().unwrap();
    let (status, artifact) = decide(&desk, proposal, "confirm").await;
    assert_eq!(status, 200);
    let done = &artifact["payload"]["blocks"][0];
    assert_eq!((done["status"].as_str(), done["record"]["id"].as_str()), (Some("applied"), Some(id.as_str())));
    // Through the screen's own route: the other fields are untouched and the change replicates.
    assert_eq!(count(&desk, phone).await, 1);
    assert_eq!(
        count(&desk, "SELECT COUNT(*) FROM clients WHERE notes = 'Fidèle' AND first_name = 'Jean' AND email = 'jean@example.fr'").await,
        1
    );
    assert_eq!(count(&desk, changes).await, before + 1);

    // A second click does nothing.
    assert_eq!(decide(&desk, proposal, "confirm").await.0, 409);
    assert_eq!(count(&desk, changes).await, before + 1);

    // The next message tells the model what became of it.
    model.will_answer(saying(&["Bien."]));
    desk.chat(Some(events[0]["conversation_id"].as_str().unwrap()), "Merci").await;
    let history = model.calls().last().unwrap().body["messages"][2]["content"].as_str().unwrap().to_string();
    assert!(history.ends_with("[Proposition update_client : confirmée et faite]"), "{history}");
    desk.close();
}

#[tokio::test]
async fn a_refused_or_outdated_proposal_changes_nothing() {
    let (openrouter, model) = stand_in().await;
    let desk = Desk::with_key(&openrouter).await;
    a_client(&desk).await;
    allow(&desk, "protected").await;
    let change = |phone: &str| {
        json!({ "action": "update_client", "target": { "source": "q1", "row": 0 }, "fields": { "phone": phone } })
    };

    model.will_answer(calling("query", json!({ "dataset": "clients", "columns": ["client"] })));
    model.will_answer(calling("propose", change("07 00 00 00 01")));
    model.will_answer(calling("propose", change("07 00 00 00 02")));
    // Not offered, whatever it is called.
    model.will_answer(calling("propose", json!({ "action": "delete_client", "target": { "source": "q1", "row": 0 } })));
    model.will_answer(calling("propose", json!({ "action": "validate_invoice" })));
    model.will_answer(calling("propose", json!({ "action": "update_client", "target": { "source": "q1", "row": 0 }, "fields": { "credit_limit_cents": 1 } })));
    model.will_answer(saying(&["Voilà."]));
    let events = desk.chat(None, "Change son numéro").await;
    let ids: Vec<String> = pages(&events).iter().map(|p| p["blocks"][0]["id"].as_str().unwrap().to_string()).collect();
    assert_eq!(ids.len(), 2);
    let failed = events.iter().filter(|e| e["type"] == "step" && e["state"] == "failed").count();
    assert_eq!(failed, 3);

    let (_, rejected) = decide(&desk, &ids[0], "reject").await;
    assert_eq!(rejected["payload"]["blocks"][0]["status"], "rejected");
    assert_eq!(decide(&desk, &ids[0], "confirm").await.0, 409);

    // The record moved on since the proposal was made.
    sqlx::query("UPDATE clients SET phone = '06 00 00 00 99'").execute(&desk.state.db).await.unwrap();
    let (status, outdated) = decide(&desk, &ids[1], "confirm").await;
    assert_eq!(status, 200);
    assert_eq!(outdated["payload"]["blocks"][0]["status"], "failed");
    assert!(outdated["payload"]["blocks"][0]["error"].as_str().unwrap().contains("a changé depuis"));
    assert_eq!(count(&desk, "SELECT COUNT(*) FROM clients WHERE phone = '06 00 00 00 99'").await, 1);

    assert_eq!(decide(&desk, "nothing", "confirm").await.0, 404);
    desk.close();
}

#[tokio::test]
async fn every_kind_of_change_can_be_proposed_and_confirmed() {
    let (openrouter, model) = stand_in().await;
    let desk = Desk::with_key(&openrouter).await;
    allow(&desk, "protected").await;
    // One exchange: what the model asks, then every proposal it made is confirmed.
    async fn run(desk: &Desk, model: &StandIn, calls: Vec<(&str, Value)>) -> Vec<Value> {
        for (name, arguments) in calls {
            model.will_answer(calling(name, arguments));
        }
        model.will_answer(saying(&["Fait."]));
        let events = desk.chat(None, "Vas-y").await;
        let told: Vec<&str> = events.iter().filter(|e| e["state"] == "failed").map(|e| e["label"].as_str().unwrap()).collect();
        assert!(told.is_empty(), "{told:?} {}", model.calls().last().unwrap().body["messages"].as_array().unwrap().last().unwrap());
        let mut done = Vec::new();
        for page in pages(&events) {
            let block = &page["blocks"][0];
            if block["type"] != "proposal" {
                continue;
            }
            let (status, artifact) = decide(desk, block["id"].as_str().unwrap(), "confirm").await;
            assert_eq!(status, 200);
            let after = artifact["payload"]["blocks"][0].clone();
            assert_eq!(after["status"], "applied", "{after}");
            done.push(after);
        }
        done
    }

    run(&desk, &model, vec![
        ("propose", json!({ "action": "create_client", "fields": { "last_name": "Martin", "first_name": "Léa", "phone": "06 55 66 77 88" } })),
        ("propose", json!({ "action": "create_product", "fields": { "name": "Bougie", "selling_price": 8.9, "vat_rate": 20, "low_stock_threshold": 2 } })),
    ])
    .await;
    assert_eq!(count(&desk, "SELECT selling_price_ttc_cents FROM products WHERE name = 'Bougie' AND vat_rate_bp = 2000").await, 890);

    run(&desk, &model, vec![
        ("query", json!({ "dataset": "clients", "columns": ["client"] })),
        ("query", json!({ "dataset": "products", "columns": ["product"] })),
        ("propose", json!({ "action": "create_vehicle", "client": { "source": "q1" }, "fields": { "make": "Honda", "model": "CB 500", "year": 2024, "plate_number": "AB-123-CD" } })),
        ("propose", json!({ "action": "stock_movement", "target": { "source": "q2" }, "fields": { "quantity": 5, "reason": "Livraison" } })),
        ("propose", json!({ "action": "update_product", "target": { "source": "q2" }, "fields": { "selling_price": 9.5 } })),
        ("propose", json!({ "action": "create_quote", "client": { "source": "q1" }, "lines": [{ "product": { "source": "q2" }, "quantity": 2 }, { "label": "Pose", "unit_price_ttc": 30 }] })),
    ])
    .await;
    assert_eq!(count(&desk, "SELECT COUNT(*) FROM vehicles WHERE make = 'Honda' AND year = 2024").await, 1);
    assert_eq!(count(&desk, "SELECT stock_milli FROM products WHERE name = 'Bougie'").await, 5000);
    assert_eq!(count(&desk, "SELECT selling_price_ttc_cents FROM products WHERE name = 'Bougie'").await, 950);
    assert_eq!(count(&desk, "SELECT low_stock_threshold FROM products WHERE name = 'Bougie'").await, 2);
    // A draft quote, with no number yet; the price of the product is the one it had when proposed.
    assert_eq!(count(&desk, "SELECT total_ttc_cents FROM sales WHERE status = 'quote' AND reference IS NULL AND locked_at IS NULL").await, 4780);

    run(&desk, &model, vec![
        ("query", json!({ "dataset": "clients", "columns": ["client"] })),
        ("query", json!({ "dataset": "vehicles", "columns": ["vehicle"] })),
        ("propose", json!({ "action": "create_order", "client": { "source": "q1" }, "vehicle": { "source": "q2" }, "fields": { "label": "Révision", "promised_at": "2026-12-02", "planned_hours": 1.5 } })),
        ("propose", json!({ "action": "update_vehicle", "target": { "source": "q2" }, "fields": { "odometer_value": 12000 } })),
    ])
    .await;
    assert_eq!(count(&desk, "SELECT COUNT(*) FROM vehicles WHERE odometer_value = 12000 AND plate_number = 'AB-123-CD' AND client_id IS NOT NULL").await, 1);

    let done = run(&desk, &model, vec![
        ("query", json!({ "dataset": "workshop_orders", "columns": ["order", "status"] })),
        ("propose", json!({ "action": "update_order", "target": { "source": "q1" }, "fields": { "status": "in_progress" } })),
    ])
    .await;
    assert_eq!(done[0]["changes"], json!([{ "label": "État", "before": "En attente", "after": "En cours" }]));
    assert_eq!(count(&desk, "SELECT COUNT(*) FROM workshop_orders WHERE status = 'in_progress' AND label = 'Révision' AND vehicle_id IS NOT NULL").await, 1);
    desk.close();
}

#[tokio::test]
async fn how_many_clients_is_answered_after_a_garbled_try() {
    let (openrouter, model) = stand_in().await;
    let desk = Desk::with_key(&openrouter).await;
    customers(&desk).await;
    allow(&desk, "protected").await;

    // What Gemini 2.5 Flash sent when a parameter was called `as`.
    model.will_answer(calling("query", json!({ "totals": [{ "fn": "count", "as1": "nombre_de_clients" }], "datas1et": "clients" })));
    model.will_answer(calling("query", json!({ "dataset": "clients", "totals": { "fn": "count" } })));
    // Counting the lines of a count would say 1: refused, then asked the right way.
    model.will_answer(calling("show_page", json!({ "title": "Clients", "blocks": [{ "type": "kpis", "items": [{ "label": "Clients", "source": "q1", "stat": "rows" }] }] })));
    model.will_answer(calling("show_page", json!({ "title": "Clients", "blocks": [{ "type": "kpis", "items": [{ "label": "Clients", "source": "q1", "stat": "total" }] }] })));
    model.will_answer(saying(&["Deux clients sont enregistrés."]));
    let events = desk.chat(None, "Combien de clients sont enregistré ?").await;

    let steps: Vec<&str> = events.iter().filter(|e| e["type"] == "step" && e["state"] != "running").map(|e| e["state"].as_str().unwrap()).collect();
    assert_eq!(steps, ["failed", "done", "failed", "done"]);
    let page = events.iter().find(|e| e["type"] == "page").expect("a page");
    assert_eq!(page["page"]["blocks"][0]["items"][0]["value"], 2);
    let calls = model.calls();
    let told = |call: usize| calls[call].body["messages"].as_array().unwrap().last().unwrap()["content"].as_str().unwrap().to_string();
    assert!(told(1).contains("rappelle l'outil toi-même") && told(1).contains("dataset"), "{}", told(1));
    assert!(told(3).contains("calcul d'une seule ligne"), "{}", told(3));

    // Read again without a model, the figure follows.
    sqlx::query("INSERT INTO clients (id, last_name, created_at, updated_at) VALUES ('c-3', 'Neuf', 'x', 'x')")
        .execute(&desk.state.db)
        .await
        .unwrap();
    let id = page["id"].as_str().unwrap();
    let fresh: Value = desk
        .call(reqwest::Method::POST, &format!("/api/assistant/artifacts/{id}/refresh"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(fresh["payload"]["blocks"][0]["items"][0]["value"], 3);
    desk.close();
}

#[tokio::test]
async fn a_model_whose_calls_are_all_refused_is_stopped_early() {
    let (openrouter, model) = stand_in().await;
    let desk = Desk::with_key(&openrouter).await;
    allow(&desk, "protected").await;
    for _ in 0..8 {
        model.will_answer(calling("query", json!({ "datas1et": "clients" })));
    }
    let events = desk.chat(None, "Combien de clients ?").await;
    assert_eq!(model.calls().len(), 3, "each try is paid for");
    assert!(deltas(&events).concat().contains("Je n'arrive pas à lire les données"));
    assert_eq!(kinds(&events).last(), Some(&"done"));
    desk.close();
}

fn silence() -> Answer {
    Answer::Stream(vec![stream_of(&[]).into_bytes()])
}

fn count_clients() -> Answer {
    calling("query", json!({ "dataset": "clients", "totals": [{ "fn": "count", "name": "nombre" }] }))
}

#[tokio::test]
async fn a_model_silent_after_reading_is_asked_once_more() {
    let (openrouter, model) = stand_in().await;
    let desk = Desk::with_key(&openrouter).await;
    customers(&desk).await;
    allow(&desk, "protected").await;
    model.will_answer(count_clients());
    model.will_answer(silence());
    model.will_answer(saying(&["Deux clients."]));

    let events = desk.chat(None, "Combien y a-t-il de clients ?").await;
    assert_eq!(deltas(&events).concat(), "Deux clients.");
    let calls = model.calls();
    assert_eq!(calls.len(), 3);
    assert_eq!(calls[1].body["messages"], calls[2].body["messages"], "the same request again");
    desk.close();
}

#[tokio::test]
async fn a_model_that_stays_silent_leaves_what_was_read_on_the_canvas() {
    let (openrouter, model) = stand_in().await;
    let desk = Desk::with_key(&openrouter).await;
    customers(&desk).await;
    allow(&desk, "protected").await;
    model.will_answer(count_clients());
    model.will_answer(silence());
    model.will_answer(silence());

    let events = desk.chat(None, "Combien y a-t-il de clients ?").await;
    assert_eq!(model.calls().len(), 3, "asked again once, not more");
    assert_eq!(kinds(&events), ["start", "step", "step", "page", "delta", "done"]);
    assert_eq!(deltas(&events), ["Voici le résultat de la lecture des données."]);
    let page = &events[3]["page"];
    assert_eq!(page["title"], "Clients");
    assert_eq!(page["blocks"][0]["items"][0]["label"], "Nombre");
    assert_eq!(page["blocks"][0]["items"][0]["value"], 2);
    let id = events[0]["conversation_id"].as_str().unwrap();
    assert_eq!(stored(&desk.conversation(id).await)[1].1, "Voici le résultat de la lecture des données.");

    // A list is laid as a table; its names are real on screen and not sent.
    model.will_answer(calling("query", json!({ "dataset": "clients", "columns": ["client"] })));
    model.will_answer(silence());
    model.will_answer(silence());
    let second = desk.chat(Some(id), "Lesquels ?").await;
    let page = &second.iter().find(|e| e["type"] == "page").unwrap()["page"];
    assert_eq!(page["blocks"][0]["type"], "table");
    assert_eq!(page["sources"]["q1"]["table"]["rows"][0][0]["label"], "Dupont Jean");
    model.calls().iter().for_each(|call| holds_no_one(&call.body));
    desk.close();
}

#[tokio::test]
async fn a_page_laid_without_a_word_says_so_on_screen() {
    let (openrouter, model) = stand_in().await;
    let desk = Desk::with_key(&openrouter).await;
    allow(&desk, "protected").await;
    model.will_answer(count_clients());
    model.will_answer(calling("show_page", json!({ "title": "Clients", "blocks": [{ "type": "divider" }] })));
    model.will_answer(silence());

    let events = desk.chat(None, "Combien ?").await;
    assert_eq!(model.calls().len(), 3, "the page answers: no retry");
    assert_eq!(deltas(&events), ["Le résultat est affiché sur le canevas."]);
    desk.close();
}

#[tokio::test]
async fn the_model_is_told_the_shops_vehicle_categories_and_proposes_in_them() {
    let (openrouter, model) = stand_in().await;
    let desk = Desk::with_key(&openrouter).await;
    crate::local_server::test_support::sort_vehicles_into(&desk.state, &[("moto", "Moto"), ("quad-electrique", "Quad électrique")]).await;
    a_client(&desk).await;
    allow(&desk, "protected").await;

    model.will_answer(calling("query", json!({ "dataset": "clients", "columns": ["client"] })));
    model.will_answer(calling(
        "propose",
        json!({ "action": "create_vehicle", "client": { "source": "q1" }, "fields": { "make": "CFMoto", "model": "CForce", "vehicle_type": "Quad électrique" } }),
    ));
    model.will_answer(saying(&["Voici ma proposition."]));
    let events = desk.chat(None, "Ajoute son quad").await;

    // Told to both tools that take a vehicle type.
    let told = model.calls()[0].body["tools"].to_string();
    assert_eq!(told.matches("moto « Moto »|quad-electrique « Quad électrique »").count(), 2, "{told}");
    assert!(!told.contains("bicycle"), "{told}");

    let page = pages(&events).into_iter().find(|page| page["blocks"][0]["type"] == "proposal").expect("a proposal");
    let block = &page["blocks"][0];
    assert!(block["changes"].as_array().unwrap().contains(&json!({ "label": "Type", "before": null, "after": "Quad électrique" })), "{block}");
    let (status, artifact) = decide(&desk, block["id"].as_str().unwrap(), "confirm").await;
    assert_eq!(status, 200);
    assert_eq!(artifact["payload"]["blocks"][0]["status"], "applied", "{artifact}");
    assert_eq!(count(&desk, "SELECT COUNT(*) FROM vehicles WHERE make = 'CFMoto' AND vehicle_type = 'quad-electrique'").await, 1);
    desk.close();
}
