//! One answer of the model: its stream is read, the tools it calls are run, and their results
//! given back to it until it has nothing more to ask, within a limit of rounds.

use serde_json::{json, Map, Value};
use tokio::sync::mpsc;

use super::actions::Proposal;
use super::mask::Revealer;
use super::tools::{self, Page, Toolbox};
use super::{chat_completions_url, drain_sse_lines, extract_error_message, llm_client};
use crate::local_server::error::{LocalError, LocalResult};

/// How many times in one answer the model may be asked again with the results of its tools.
const MAX_ROUNDS: usize = 8;
/// How many rounds in a row may bring nothing but refused calls: every round is paid for.
const MAX_REFUSED_ROUNDS: usize = 3;
const MAX_TOKENS: u32 = 8192;

#[derive(Debug, Clone)]
pub enum AgentEvent {
    /// The next piece of the answer, as the screen shows it.
    Delta(String),
    Step { id: String, label: String, state: StepState },
    /// A page, and the proposal it asks to confirm.
    Page(Box<Page>, Option<Box<Proposal>>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepState {
    Running,
    Done,
    Failed,
}

impl StepState {
    pub fn name(self) -> &'static str {
        match self {
            StepState::Running => "running",
            StepState::Done => "done",
            StepState::Failed => "failed",
        }
    }
}

/// An answer being made. What it holds stays readable when the model fails halfway.
pub struct Run {
    pub base: String,
    pub key: String,
    pub model: String,
    /// Everything sent to the model, growing with its tool calls and their results.
    pub messages: Vec<Value>,
    pub tools: Toolbox,
    /// The answer as the screen shows it.
    pub shown: String,
    /// The answer as the model wrote it, placeholders included.
    pub written: String,
    /// What OpenRouter charged, in its credits (US dollars).
    pub cost: Option<f64>,
    pub pages: usize,
}

#[derive(Debug, Default, Clone)]
struct Call {
    id: String,
    name: String,
    arguments: String,
}

/// What one request to the model brought back.
#[derive(Debug, Default)]
struct Round {
    content: String,
    calls: Vec<Call>,
    /// Given back to the model as they came: some models need them to go on after a tool.
    reasoning: Vec<Value>,
}

fn text_of<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

fn merge_call(calls: &mut Vec<(u64, Call)>, piece: &Value) {
    let index = piece.get("index").and_then(Value::as_u64).unwrap_or(0);
    let at = match calls.iter().position(|(i, _)| *i == index) {
        Some(at) => at,
        None => {
            calls.push((index, Call::default()));
            calls.len() - 1
        }
    };
    let call = &mut calls[at].1;
    if let Some(id) = text_of(piece, "id").filter(|id| !id.is_empty()) {
        call.id = id.to_string();
    }
    if let Some(function) = piece.get("function") {
        if let Some(name) = text_of(function, "name").filter(|name| !name.is_empty()) {
            call.name = name.to_string();
        }
        if let Some(arguments) = text_of(function, "arguments") {
            call.arguments.push_str(arguments);
        }
    }
}

/// Pieces of one reasoning block share their index and type; their texts follow one another.
fn merge_reasoning(blocks: &mut Vec<Value>, piece: &Value) {
    let Some(piece) = piece.as_object() else { return };
    let same = |block: &Value| block.get("index") == piece.get("index") && block.get("type") == piece.get("type");
    let Some(block) = blocks.iter_mut().find(|block| same(block)).and_then(Value::as_object_mut) else {
        blocks.push(Value::Object(piece.clone()));
        return;
    };
    for (key, value) in piece {
        match (key.as_str(), value) {
            ("text" | "summary" | "data", Value::String(more)) => {
                let so_far = block.get(key).and_then(Value::as_str).unwrap_or_default();
                let whole = format!("{so_far}{more}");
                block.insert(key.clone(), Value::String(whole));
            }
            (_, Value::Null) => {}
            _ => {
                block.insert(key.clone(), value.clone());
            }
        }
    }
}

/// The request was not answered; nothing of it is shown.
async fn request(run: &Run) -> LocalResult<reqwest::Response> {
    let mut body = Map::new();
    body.insert("model".into(), json!(run.model));
    body.insert("stream".into(), json!(true));
    body.insert("messages".into(), json!(run.messages));
    body.insert("max_tokens".into(), json!(MAX_TOKENS));
    // Only providers that neither keep what is sent for later nor train on it.
    body.insert("provider".into(), json!({ "data_collection": "deny" }));
    if run.tools.offered() {
        body.insert("tools".into(), tools::definitions(&run.tools.categories));
    }

    let response = llm_client()
        .post(chat_completions_url(&run.base))
        .header("Authorization", format!("Bearer {}", run.key))
        .header("HTTP-Referer", "https://motodesk.local")
        .header("X-Title", "Motodesk")
        .json(&body)
        .send()
        .await
        .map_err(|e| {
            tracing::warn!(error = %e, "OpenRouter could not be reached");
            LocalError::BadRequest("OpenRouter injoignable : vérifiez la connexion internet.".into())
        })?;

    let status = response.status();
    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        let msg = extract_error_message(&body)
            .unwrap_or_else(|| format!("OpenRouter a répondu HTTP {status}."));
        return Err(LocalError::BadRequest(msg));
    }
    Ok(response)
}

async fn say(run: &mut Run, shown: String, events: &mpsc::Sender<AgentEvent>) {
    if shown.is_empty() {
        return;
    }
    run.shown.push_str(&shown);
    // Nobody listening any more: the answer is still made, and kept.
    let _ = events.send(AgentEvent::Delta(shown)).await;
}

/// One request and its whole stream.
async fn round(run: &mut Run, events: &mpsc::Sender<AgentEvent>) -> LocalResult<Round> {
    let mut response = request(run).await?;
    let mut buffer: Vec<u8> = Vec::new();
    let mut revealer = Revealer::default();
    let mut round = Round::default();
    let mut calls: Vec<(u64, Call)> = Vec::new();
    // What an earlier round wrote is a paragraph of its own.
    let separate = !run.written.is_empty();

    'stream: loop {
        let chunk = match response.chunk().await {
            Ok(Some(chunk)) => chunk,
            Ok(None) => break,
            Err(e) => return Err(LocalError::BadRequest(format!("Flux OpenRouter interrompu ({e})."))),
        };
        buffer.extend_from_slice(&chunk);
        for data in drain_sse_lines(&mut buffer) {
            if data == "[DONE]" {
                break 'stream;
            }
            let Ok(value) = serde_json::from_str::<Value>(&data) else { continue };
            if let Some(error) = value.get("error").filter(|e| !e.is_null()) {
                let message = text_of(error, "message").filter(|m| !m.is_empty()).unwrap_or("Erreur OpenRouter.");
                return Err(LocalError::BadRequest(message.to_string()));
            }
            if let Some(cost) = value.pointer("/usage/cost").and_then(Value::as_f64) {
                run.cost = Some(run.cost.unwrap_or(0.0) + cost);
            }
            let Some(delta) = value.pointer("/choices/0/delta") else { continue };
            if let Some(pieces) = delta.get("tool_calls").and_then(Value::as_array) {
                pieces.iter().for_each(|piece| merge_call(&mut calls, piece));
            }
            if let Some(pieces) = delta.get("reasoning_details").and_then(Value::as_array) {
                pieces.iter().for_each(|piece| merge_reasoning(&mut round.reasoning, piece));
            }
            if let Some(text) = text_of(delta, "content").filter(|t| !t.is_empty()) {
                if round.content.is_empty() && separate {
                    run.written.push_str("\n\n");
                    say(run, "\n\n".into(), events).await;
                }
                round.content.push_str(text);
                run.written.push_str(text);
                let shown = revealer.push(text, &run.tools.vault);
                say(run, shown, events).await;
            }
        }
    }
    let rest = revealer.finish(&run.tools.vault);
    say(run, rest, events).await;

    calls.sort_by_key(|(index, _)| *index);
    round.calls = calls
        .into_iter()
        .enumerate()
        .map(|(i, (_, mut call))| {
            if call.id.is_empty() {
                call.id = format!("call_{i}");
            }
            call
        })
        .collect();
    Ok(round)
}

/// Make the answer. Steps, pages and text are told on `events` as they come.
pub async fn run(run: &mut Run, events: &mpsc::Sender<AgentEvent>) -> LocalResult<()> {
    let mut refused_rounds = 0;
    let mut retried = false;
    let mut stopped = "L'assistant s'est arrêté après trop d'étapes : précisez la demande.";
    for number in 0..MAX_ROUNDS {
        let answered = round(run, events).await?;
        if answered.calls.is_empty() || !run.tools.offered() {
            // Some models now and then answer a tool's result with nothing at all: they are
            // asked once more, and failing that the person is shown what was read for them.
            let silent = number > 0 && answered.content.is_empty() && answered.calls.is_empty() && run.pages == 0;
            if silent && !retried {
                retried = true;
                continue;
            }
            if let Some(page) = silent.then(|| run.tools.result_page()).flatten() {
                run.pages += 1;
                let _ = events.send(AgentEvent::Page(Box::new(page), None)).await;
                let found = "Voici le résultat de la lecture des données.";
                let found = if run.written.is_empty() { found.to_string() } else { format!("\n\n{found}") };
                run.written.push_str(&found);
                say(run, found, events).await;
            }
            return Ok(());
        }

        let mut said = json!({
            "role": "assistant",
            "content": if answered.content.is_empty() { Value::Null } else { json!(answered.content) },
            "tool_calls": answered.calls.iter().map(|call| json!({
                "id": call.id,
                "type": "function",
                "function": { "name": call.name, "arguments": call.arguments },
            })).collect::<Vec<_>>(),
        });
        if !answered.reasoning.is_empty() {
            said["reasoning_details"] = Value::Array(answered.reasoning);
        }
        run.messages.push(said);

        let mut refused = 0;
        for (i, call) in answered.calls.iter().enumerate() {
            let id = format!("{number}-{i}");
            let label = tools::step_label(&call.name, &call.arguments);
            let step = |state| AgentEvent::Step { id: id.clone(), label: label.clone(), state };
            let _ = events.send(step(StepState::Running)).await;
            let outcome = run.tools.run(&call.name, &call.arguments).await;
            let state = if outcome.reply.get("error").is_some() { StepState::Failed } else { StepState::Done };
            refused += usize::from(state == StepState::Failed);
            if let Some(page) = outcome.page {
                run.pages += 1;
                let _ = events.send(AgentEvent::Page(Box::new(page), outcome.proposal.map(Box::new))).await;
            }
            let _ = events.send(step(state)).await;
            run.messages.push(json!({
                "role": "tool",
                "tool_call_id": call.id,
                "content": outcome.reply.to_string(),
            }));
        }
        refused_rounds = if refused == answered.calls.len() { refused_rounds + 1 } else { 0 };
        if refused_rounds >= MAX_REFUSED_ROUNDS {
            stopped = "Je n'arrive pas à lire les données pour répondre à cette demande. Reformulez-la, ou essayez un autre modèle dans les paramètres.";
            break;
        }
    }
    let stopped = if run.written.is_empty() { stopped.to_string() } else { format!("\n\n{stopped}") };
    run.written.push_str(&stopped);
    say(run, stopped, events).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_arrives_in_pieces() {
        let mut calls = Vec::new();
        merge_call(&mut calls, &json!({ "index": 0, "id": "a", "type": "function", "function": { "name": "query", "arguments": "" } }));
        merge_call(&mut calls, &json!({ "index": 1, "id": "b", "function": { "name": "show_page", "arguments": "{\"ti" } }));
        merge_call(&mut calls, &json!({ "index": 0, "function": { "arguments": "{\"dataset\":" } }));
        merge_call(&mut calls, &json!({ "index": 0, "function": { "arguments": "\"sales\"}" } }));
        let calls: Vec<(&str, &str, &str)> = calls.iter().map(|(_, c)| (c.id.as_str(), c.name.as_str(), c.arguments.as_str())).collect();
        assert_eq!(calls, [("a", "query", "{\"dataset\":\"sales\"}"), ("b", "show_page", "{\"ti")]);
    }

    #[test]
    fn reasoning_pieces_are_put_back_together() {
        let mut blocks = Vec::new();
        merge_reasoning(&mut blocks, &json!({ "index": 0, "type": "reasoning.text", "text": "Je lis", "signature": null }));
        merge_reasoning(&mut blocks, &json!({ "index": 0, "type": "reasoning.text", "text": " les ventes", "signature": "sig" }));
        merge_reasoning(&mut blocks, &json!({ "index": 1, "type": "reasoning.encrypted", "data": "abc" }));
        assert_eq!(
            blocks,
            [
                json!({ "index": 0, "type": "reasoning.text", "text": "Je lis les ventes", "signature": "sig" }),
                json!({ "index": 1, "type": "reasoning.encrypted", "data": "abc" }),
            ]
        );
    }
}
