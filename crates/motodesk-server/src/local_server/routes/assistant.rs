//! OpenRouter credentials and streamed chat. The key stays in the OS
//! keychain — never in `app_settings`, which mesh-replicate.

use std::convert::Infallible;

use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::sse::{Event, KeepAlive, Sse},
    routing::{get, post},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;

use crate::local_server::assistant::access::{self, Access, DataAccess};
use crate::local_server::assistant::actions::{self, Api};
use crate::local_server::assistant::agent::{self, AgentEvent, Run};
use crate::local_server::assistant::mask::Vault;
use crate::local_server::assistant::query::{self, Table};
use crate::local_server::assistant::tools::{self, Page, Toolbox};
use crate::local_server::assistant::{self, ArtifactRow, Conversation, ConversationSummary, Finished, Sent};
use crate::local_server::auth_guard::AdminUser;
use crate::local_server::error::{LocalError, LocalResult};
use crate::local_server::local_accounts;
use crate::local_server::routes::vehicle_categories;
use crate::local_server::secrets;
use crate::local_server::state::SharedState;

pub fn router() -> Router<SharedState> {
    Router::new()
        .route(
            "/api/assistant/credentials",
            get(get_credentials)
                .put(put_credentials)
                .delete(delete_credentials),
        )
        .route("/api/assistant/test", post(test_connection))
        .route("/api/assistant/access", get(get_access).put(put_access))
        .route("/api/assistant/messages/:id/sent", get(get_sent))
        .route("/api/assistant/conversations/:id/stop", post(stop_answer))
        .route("/api/assistant/artifacts/:id/refresh", post(refresh_page))
        .route("/api/assistant/artifacts/:id/sources/:source", get(whole_source))
        .route("/api/assistant/proposals/:id/confirm", post(confirm_proposal))
        .route("/api/assistant/proposals/:id/reject", post(reject_proposal))
        .route("/api/assistant/conversations", get(list_conversations))
        .route(
            "/api/assistant/conversations/:id",
            get(get_conversation).delete(delete_conversation),
        )
        .route("/api/assistant/chat", post(chat))
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct CredentialsStatus {
    pub configured: bool,
    pub hint: Option<String>,
}

#[derive(Debug, Deserialize)]
struct PutBody {
    api_key: String,
}

#[derive(Debug, Serialize)]
struct TestResult {
    ok: bool,
    model_count: usize,
}

#[derive(Debug, Deserialize)]
struct ModelsResponse {
    #[serde(default)]
    data: Vec<serde_json::Value>,
}

/// Last-four hint so the UI can confirm a key is stored without echoing it.
pub fn credential_hint(key: &str) -> String {
    let trimmed = key.trim();
    let count = trimmed.chars().count();
    if count < 8 {
        return "••••".into();
    }
    let prefix: String = trimmed.chars().take(4).collect();
    let suffix: String = trimmed
        .chars()
        .rev()
        .take(4)
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    format!("{prefix}…{suffix}")
}

pub fn parse_api_key(raw: &str) -> LocalResult<String> {
    let key = raw.trim();
    if key.is_empty() {
        return Err(LocalError::BadRequest("La clé OpenRouter est vide.".into()));
    }
    if key.len() < 8 {
        return Err(LocalError::BadRequest(
            "La clé OpenRouter est trop courte.".into(),
        ));
    }
    Ok(key.to_string())
}

pub fn status_from_key(key: Option<&str>) -> CredentialsStatus {
    match key {
        Some(k) if !k.is_empty() => CredentialsStatus {
            configured: true,
            hint: Some(credential_hint(k)),
        },
        _ => CredentialsStatus {
            configured: false,
            hint: None,
        },
    }
}

pub fn require_stored_key(key: Option<String>) -> LocalResult<String> {
    key.filter(|k| !k.is_empty()).ok_or_else(|| {
        LocalError::BadRequest("Aucune clé OpenRouter n'est enregistrée.".into())
    })
}

fn status_now(data_dir: &std::path::Path) -> LocalResult<CredentialsStatus> {
    let key = secrets::load_openrouter_key(data_dir)?;
    Ok(status_from_key(key.as_deref()))
}

async fn get_credentials(
    State(state): State<SharedState>,
) -> LocalResult<Json<CredentialsStatus>> {
    Ok(Json(status_now(&state.data_dir)?))
}

async fn put_credentials(
    State(state): State<SharedState>,
    _admin: AdminUser,
    Json(body): Json<PutBody>,
) -> LocalResult<Json<CredentialsStatus>> {
    let key = parse_api_key(&body.api_key)?;
    secrets::store_openrouter_key(&state.data_dir, &key)?;
    Ok(Json(status_now(&state.data_dir)?))
}

async fn delete_credentials(
    State(state): State<SharedState>,
    _admin: AdminUser,
) -> LocalResult<StatusCode> {
    secrets::clear_openrouter_key(&state.data_dir)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn test_connection(
    State(state): State<SharedState>,
    _admin: AdminUser,
) -> LocalResult<Json<TestResult>> {
    let key = require_stored_key(secrets::load_openrouter_key(&state.data_dir)?)?;

    let response = assistant::llm_client()
        .get(assistant::models_url(&state.openrouter_url))
        .header("Authorization", format!("Bearer {key}"))
        .header("HTTP-Referer", "https://motodesk.local")
        .header("X-Title", "Motodesk")
        .send()
        .await
        .map_err(|e| {
            tracing::warn!(error = %e, "OpenRouter could not be reached");
            LocalError::BadRequest("OpenRouter injoignable : vérifiez la connexion internet.".into())
        })?;

    let status = response.status();
    if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
        return Err(LocalError::BadRequest(
            "Clé OpenRouter refusée.".into(),
        ));
    }
    if !status.is_success() {
        return Err(LocalError::BadRequest(format!(
            "OpenRouter a répondu HTTP {status}."
        )));
    }

    let body = response
        .json::<ModelsResponse>()
        .await
        .unwrap_or(ModelsResponse { data: Vec::new() });

    Ok(Json(TestResult {
        ok: true,
        model_count: body.data.len(),
    }))
}

#[derive(Debug, Deserialize)]
struct AccessBody {
    level: DataAccess,
    #[serde(default = "yes")]
    enabled: bool,
}

fn yes() -> bool {
    true
}

/// Stop the answer being made. What it wrote so far is kept; nothing more is asked of the model.
async fn stop_answer(Path(id): Path<String>) -> StatusCode {
    assistant::stop_answer(&id);
    StatusCode::NO_CONTENT
}

/// Nothing is sent until someone chose what may be, nor while the assistant is turned off.
fn may_send(data_dir: &std::path::Path) -> LocalResult<()> {
    let access = access::load(data_dir);
    if access.chosen_at.is_none() {
        return Err(LocalError::Conflict(
            "Avant le premier message, un administrateur doit choisir sur l'écran de l'assistant ce qui peut être envoyé.".into(),
        ));
    }
    if !access.enabled {
        return Err(LocalError::Conflict("L'assistant est désactivé sur ce poste.".into()));
    }
    Ok(())
}

async fn get_access(State(state): State<SharedState>) -> LocalResult<Json<Access>> {
    Ok(Json(access::load(&state.data_dir)))
}

async fn put_access(
    State(state): State<SharedState>,
    _admin: AdminUser,
    Json(body): Json<AccessBody>,
) -> LocalResult<Json<Access>> {
    Ok(Json(access::store(&state.data_dir, body.level, body.enabled)?))
}

/// What was sent to the model holds the shop's data: someone must be signed in, as on the
/// screens that show it.
async fn get_sent(
    State(state): State<SharedState>,
    Path(id): Path<String>,
) -> LocalResult<Json<Sent>> {
    local_accounts::session_user(&state.db)
        .await?
        .ok_or(LocalError::Unauthorized)?;
    Ok(Json(assistant::sent_for_message(&state.db, &id).await?))
}

/// The service's own routes, as the assistant's proposals read and write through them.
fn own_api(state: &SharedState) -> Api {
    Api { router: crate::local_server::loopback_api(state.clone()), token: state.local_token.clone() }
}

/// Run what a person confirmed. This route is the only way a proposal is ever run.
async fn confirm_proposal(
    State(state): State<SharedState>,
    Path(id): Path<String>,
) -> LocalResult<Json<ArtifactRow>> {
    local_accounts::session_user(&state.db)
        .await?
        .ok_or(LocalError::Unauthorized)?;
    let decided = assistant::take_proposal(&state.db, &id).await?;
    let outcome = if decided.expired {
        Err("Cette proposition date de plus d'un jour : demandez-la de nouveau.".to_string())
    } else {
        actions::apply(&own_api(&state), &decided.request).await
    };
    let (status, error, record) = match &outcome {
        Ok(record) => ("applied", None, Some(record)),
        Err(why) => ("failed", Some(why.as_str()), None),
    };
    let (title, payload) = assistant::close_proposal(&state.db, &id, &decided.artifact_id, status, error, record).await?;
    Ok(Json(ArtifactRow { id: decided.artifact_id, title, kind: "page".into(), payload }))
}

async fn reject_proposal(
    State(state): State<SharedState>,
    Path(id): Path<String>,
) -> LocalResult<Json<ArtifactRow>> {
    local_accounts::session_user(&state.db)
        .await?
        .ok_or(LocalError::Unauthorized)?;
    let decided = assistant::take_proposal(&state.db, &id).await?;
    let (title, payload) = assistant::close_proposal(&state.db, &id, &decided.artifact_id, "rejected", None, None).await?;
    Ok(Json(ArtifactRow { id: decided.artifact_id, title, kind: "page".into(), payload }))
}

/// Every row of one answer of a page, for a file or a printed report. Nothing leaves the PC.
async fn whole_source(
    State(state): State<SharedState>,
    Path((id, source)): Path<(String, String)>,
) -> LocalResult<Json<Table>> {
    local_accounts::session_user(&state.db)
        .await?
        .ok_or(LocalError::Unauthorized)?;
    let (_, page) = assistant::page(&state.db, &id).await?;
    let source = page.sources.get(&source).ok_or(LocalError::NotFound)?;
    let table = query::run_whole(&state.data_dir, &source.spec)
        .await
        .map_err(|refused| LocalError::BadRequest(refused.0))?;
    Ok(Json(table))
}

/// Read a page's figures again from the shop's data. No model is asked anything, so nothing
/// leaves the PC; someone must be signed in, as on the screens that show the data.
async fn refresh_page(
    State(state): State<SharedState>,
    Path(id): Path<String>,
) -> LocalResult<Json<ArtifactRow>> {
    local_accounts::session_user(&state.db)
        .await?
        .ok_or(LocalError::Unauthorized)?;
    let (title, mut page) = assistant::page(&state.db, &id).await?;
    tools::refresh(&state.data_dir, &mut page)
        .await
        .map_err(|refused| LocalError::BadRequest(refused.0))?;
    let payload = assistant::keep_page(&state.db, &id, &page).await?;
    Ok(Json(ArtifactRow { id, title, kind: "page".into(), payload }))
}

/// What the model may read now: nothing while nobody is signed in.
async fn data_access(state: &SharedState) -> LocalResult<DataAccess> {
    Ok(match local_accounts::session_user(&state.db).await? {
        Some(_) => access::load(&state.data_dir).level,
        None => DataAccess::Off,
    })
}

#[derive(Debug, Deserialize)]
struct ChatBody {
    conversation_id: Option<String>,
    message: String,
    model: String,
}

#[derive(Debug, Serialize)]
#[serde(tag = "type")]
enum ClientEvent {
    #[serde(rename = "start")]
    Start {
        conversation_id: String,
        user_message_id: String,
        assistant_message_id: String,
    },
    #[serde(rename = "delta")]
    Delta { text: String },
    /// Something the assistant is doing for this answer; sent again when it is over.
    #[serde(rename = "step")]
    Step {
        id: String,
        label: String,
        state: &'static str,
    },
    /// A page was laid on the canvas.
    #[serde(rename = "page")]
    Page {
        id: String,
        title: String,
        page: Box<Page>,
    },
    #[serde(rename = "done")]
    Done {
        title: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        cost_usd: Option<f64>,
    },
    #[serde(rename = "error")]
    Error { message: String },
}

fn sse_event(ev: &ClientEvent) -> Event {
    Event::default()
        .json_data(ev)
        .expect("assistant sse json")
}

async fn list_conversations(
    State(state): State<SharedState>,
) -> LocalResult<Json<Vec<ConversationSummary>>> {
    Ok(Json(assistant::list_conversations(&state.db).await?))
}

async fn get_conversation(
    State(state): State<SharedState>,
    Path(id): Path<String>,
) -> LocalResult<Json<Conversation>> {
    Ok(Json(assistant::get_conversation(&state.db, &id).await?))
}

async fn delete_conversation(
    State(state): State<SharedState>,
    Path(id): Path<String>,
) -> LocalResult<StatusCode> {
    assistant::delete_conversation(&state.db, &id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn chat(
    State(state): State<SharedState>,
    Json(body): Json<ChatBody>,
) -> LocalResult<Sse<ReceiverStream<Result<Event, Infallible>>>> {
    let message = body.message.trim().to_string();
    if message.is_empty() {
        return Err(LocalError::BadRequest("Le message est vide.".into()));
    }
    let model = assistant::parse_model_slug(&body.model)?;
    let key = require_stored_key(secrets::load_openrouter_key(&state.data_dir)?)?;
    may_send(&state.data_dir)?;

    let title = assistant::title_from_prompt(&message);
    let mut conv_title = title.clone();
    let conversation_id = match body
        .conversation_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(id) => {
            let existing = assistant::get_conversation(&state.db, id).await?;
            if existing.messages.is_empty() {
                assistant::set_title(&state.db, id, &title).await?;
            } else {
                conv_title = existing.title;
            }
            id.to_string()
        }
        None => assistant::create_conversation(&state.db, &title).await?,
    };

    let turn = assistant::one_answer_at_a_time(&conversation_id).await;
    let level = data_access(&state).await?;
    let user = assistant::append_message(&state.db, &conversation_id, "user", &message).await?;
    let history = assistant::history_for_model(&state.db, &conversation_id, level).await?;
    let vault = Vault::load(&state.db, &conversation_id).await?;
    let categories = vehicle_categories::load(&state.db).await?;
    let tools = Toolbox::new(state.data_dir.clone(), level, vault, own_api(&state), categories);
    let assistant_msg =
        assistant::append_message(&state.db, &conversation_id, "assistant", "").await?;

    let (tx, rx) = mpsc::channel::<Result<Event, Infallible>>(64);
    let start = ClientEvent::Start {
        conversation_id: conversation_id.clone(),
        user_message_id: user.id.clone(),
        assistant_message_id: assistant_msg.id.clone(),
    };
    let _ = tx.send(Ok(sse_event(&start))).await;

    let today = chrono::Local::now().date_naive();
    let mut messages =
        vec![json!({ "role": "system", "content": assistant::system_prompt(level, today) })];
    messages.extend(
        history
            .into_iter()
            .filter(|(_, content)| !content.is_empty())
            .map(|(role, content)| json!({ "role": role, "content": content })),
    );
    let run = Run {
        base: state.openrouter_url.clone(),
        key,
        model,
        messages,
        tools,
        shown: String::new(),
        written: String::new(),
        cost: None,
        pages: 0,
    };
    let stoppable = assistant::Stoppable::new(&conversation_id);
    let answer = Answer {
        stop: stoppable.asked.clone(),
        db: state.db.clone(),
        conversation_id,
        message_id: assistant_msg.id,
        title: conv_title,
        level,
    };
    tokio::spawn(async move {
        answer.make(run, tx).await;
        drop(stoppable);
        drop(turn);
    });

    Ok(Sse::new(ReceiverStream::new(rx)).keep_alive(KeepAlive::default()))
}

/// Where an answer goes as it is made.
struct Answer {
    stop: std::sync::Arc<tokio::sync::Notify>,
    db: sqlx::SqlitePool,
    conversation_id: String,
    message_id: String,
    title: String,
    level: DataAccess,
}

impl Answer {
    /// Pass an event on, keeping the page it brings. A listener that is gone changes nothing.
    async fn pass(&self, event: AgentEvent, tx: &mpsc::Sender<Result<Event, Infallible>>) {
        let event = match event {
            AgentEvent::Delta(text) => ClientEvent::Delta { text },
            AgentEvent::Step { id, label, state } => ClientEvent::Step {
                id,
                label,
                state: state.name(),
            },
            AgentEvent::Page(page, proposal) => {
                let kept = match assistant::add_page(&self.db, &self.conversation_id, &page).await {
                    Ok(id) => match &proposal {
                        Some(proposal) => assistant::add_proposal(&self.db, &self.conversation_id, &self.message_id, &id, proposal)
                            .await
                            .map(|()| id),
                        None => Ok(id),
                    },
                    Err(error) => Err(error),
                };
                match kept {
                    Ok(id) => ClientEvent::Page {
                        id,
                        title: page.title.clone(),
                        page,
                    },
                    Err(error) => {
                        tracing::error!(%error, "a page of the assistant could not be kept");
                        return;
                    }
                }
            }
        };
        let _ = tx.send(Ok(sse_event(&event))).await;
    }

    async fn make(self, mut run: Run, tx: mpsc::Sender<Result<Event, Infallible>>) {
        let (events_tx, mut events_rx) = mpsc::channel::<AgentEvent>(64);
        let stop = self.stop.clone();
        let work = tokio::spawn(async move {
            // Giving up the answer closes its stream: nothing more is generated or paid for.
            let result = tokio::select! {
                result = agent::run(&mut run, &events_tx) => result,
                _ = stop.notified() => {
                    let said = if run.written.is_empty() { "Réponse interrompue." } else { "\n\n(Réponse interrompue.)" };
                    run.written.push_str(said);
                    run.shown.push_str(said);
                    let _ = events_tx.send(AgentEvent::Delta(said.to_string())).await;
                    Ok(())
                }
            };
            (result, run)
        });
        while let Some(event) = events_rx.recv().await {
            self.pass(event, &tx).await;
        }

        let (result, mut run) = match work.await {
            Ok(done) => done,
            Err(join) => {
                tracing::error!(error = %join, "an answer of the assistant was interrupted");
                let message = "Une erreur inattendue a interrompu la réponse. Réessayez.".to_string();
                let _ = assistant::update_message_content(&self.db, &self.message_id, &message).await;
                let _ = tx.send(Ok(sse_event(&ClientEvent::Error { message }))).await;
                return;
            }
        };
        if let Err(error) = run.tools.vault.save(&self.db, &self.conversation_id).await {
            tracing::error!(%error, "the assistant's placeholders could not be kept");
        }

        let failed = result.err().map(|error| match error {
            LocalError::BadRequest(message) => message,
            other => other.to_string(),
        });
        let notes = run.tools.notes.join("\n");
        let (shown, mut written) = match &failed {
            Some(message) => (message.clone(), message.clone()),
            None if !run.shown.trim().is_empty() => (run.shown.clone(), run.written.clone()),
            None => {
                let nothing = if run.pages > 0 {
                    "Le résultat est affiché sur le canevas."
                } else {
                    "Le modèle n'a rien renvoyé."
                };
                // Said to whoever is listening too, not only kept: the answer on screen is made
                // of what arrives.
                let _ = tx.send(Ok(sse_event(&ClientEvent::Delta { text: nothing.to_string() }))).await;
                (nothing.to_string(), nothing.to_string())
            }
        };
        if !notes.is_empty() {
            written = format!("{written}\n\n{notes}");
        }
        let finished = Finished {
            shown: &shown,
            written: &written,
            level: self.level,
            sent: &run.messages,
            cost: run.cost,
        };
        if let Err(error) = assistant::finish_message(&self.db, &self.message_id, finished).await {
            tracing::error!(%error, "an answer of the assistant could not be kept");
        }

        let event = match failed {
            Some(message) => ClientEvent::Error { message },
            None => {
                // A model that cannot lay pages has its answer shown on the canvas.
                if run.pages == 0 && self.level == DataAccess::Off {
                    let _ = assistant::upsert_markdown_artifact(&self.db, &self.conversation_id, "Réponse", &shown)
                        .await;
                }
                ClientEvent::Done {
                    title: self.title.clone(),
                    cost_usd: run.cost,
                }
            }
        };
        let _ = tx.send(Ok(sse_event(&event))).await;
    }
}

#[cfg(test)]
mod chat_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hint_masks_the_middle() {
        assert_eq!(credential_hint("sk-or-v1-abcdefghijkl"), "sk-o…ijkl");
        assert_eq!(credential_hint("short"), "••••");
    }

    #[test]
    fn parse_rejects_blank_and_tiny_keys() {
        assert!(parse_api_key("  ").is_err());
        assert!(parse_api_key("abc").is_err());
        assert_eq!(parse_api_key("  sk-or-v1-secret  ").unwrap(), "sk-or-v1-secret");
    }

    #[test]
    fn status_reports_configured_without_the_secret() {
        let s = status_from_key(Some("sk-or-v1-abcdefghijkl"));
        assert!(s.configured);
        assert_eq!(s.hint.as_deref(), Some("sk-o…ijkl"));
        assert!(!status_from_key(None).configured);
        assert!(!status_from_key(Some("")).configured);
    }

    #[test]
    fn test_refuses_a_missing_key() {
        let err = require_stored_key(None).unwrap_err();
        assert!(matches!(err, LocalError::BadRequest(_)));
    }
}
