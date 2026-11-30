//! The Assistant: the conversations of this PC on the left, the exchange in the middle, and on
//! the right the canvas where pages are laid out.
//!
//! With an OpenRouter key on this PC, a message goes to the model: its answer is written as it
//! arrives, and the pages it lays take the canvas. Nothing is sent before an administrator has
//! chosen what may be. Without a key, the screen is a demonstration: the suggestions show what
//! the canvas can hold, with made-up data, and nothing is asked of anyone.

mod canvas;
mod export;
mod sent;
mod thread;

use std::rc::Rc;

use chrono::Utc;
use motodesk_client::assistant::{self, Access, Artifact, ArtifactBody, ChatEvent, ChatRequest, Conversation, ConversationSummary, DataAccess, Permission, Role, StepState};
use motodesk_client::ApiResult;
use motodesk_client::templates::print;
use motodesk_ui::gpui::prelude::FluentBuilder as _;
use motodesk_ui::gpui::*;
use motodesk_ui::*;

use self::thread::{DATA_QUESTIONS, PLAIN_QUESTIONS, SUGGESTIONS, Step, Turn};
use crate::assistant::AssistantState;
use crate::auth::AuthStore;
use crate::backend::{ApiExt as _, SaveExt as _};
use crate::pages::templates::sheet::Shop;
use crate::printing;
use crate::format::{date_time, humanize_error};
use crate::router::{self, Router};

/// The screens a link written by the assistant may open (`#/sales`).
pub(super) const LINKABLE: [&str; 13] = [
    router::DASHBOARD,
    router::ASSISTANT,
    router::CLIENTS,
    router::ATELIER,
    router::PARC,
    router::STOCK,
    router::SALES,
    router::BILLING,
    router::SHARED,
    router::TEMPLATES,
    router::EMPLOYEES,
    router::DATA,
    router::SETTINGS,
];

fn open_settings(cx: &mut App) {
    Router::global(cx).update(cx, |router, cx| router.go_with(router::SETTINGS, [("cat", "assistant")], cx));
}

pub struct AssistantPage {
    /// Whether this PC has a key; `None` until the service has said.
    configured: Option<bool>,
    /// The service could not say: the screen falls back to the demonstration, and says why.
    credentials_error: Option<String>,
    /// What was chosen to be sent; `None` until the service has said.
    access: Option<Access>,
    /// What is being done for the answer.
    steps: Vec<Step>,
    /// Stop was asked before the service had named the conversation.
    stop_asked: bool,
    /// The canvas takes the whole width, the conversation folded away.
    wide: bool,
    /// How the page on the canvas is looked at.
    view: canvas::View,
    /// What the tables of the page are searched for.
    search: TextModel,
    /// A page's figures are being read again.
    refreshing: bool,
    /// A file is being made.
    exporting: bool,
    /// The conversations the service keeps, the latest first. Empty without a key.
    recorded: Vec<ConversationSummary>,
    active: Option<Conversation>,
    /// The answer being written, its two messages, and the listening that stops when dropped.
    turn: Option<Turn>,
    listening: Option<Task<()>>,
    stream_error: Option<String>,
    /// Bumped by every change of conversation, so that one opened late does not replace it.
    opens: u64,

    draft: TextModel,
    query: TextModel,
    log: ScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl AssistantPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let draft = TextModel::builder().placeholder("Demander à l'assistant…").composer(6).build(window, cx);
        let query = TextModel::builder().placeholder("Rechercher…").build(window, cx);
        let search = TextModel::builder().placeholder("Filtrer les tableaux…").build(window, cx);
        let subscriptions = vec![
            draft.on_event(window, cx, |this: &mut Self, event, window, cx| match event {
                TextEvent::Submitted { with_modifier: false } => this.send_draft(window, cx),
                // The send button follows what is typed.
                TextEvent::Changed => cx.notify(),
                _ => {}
            }),
            search.on_event(window, cx, |this: &mut Self, event, _, cx| {
                if event == TextEvent::Changed {
                    this.view.query = this.search.text(cx);
                    cx.notify();
                }
            }),
            query.on_event(window, cx, |_, event, _, cx| {
                if event == TextEvent::Changed {
                    cx.notify();
                }
            }),
            cx.observe(&AssistantState::global(cx), |_, _, cx| cx.notify()),
        ];
        let mut page = Self {
            configured: None,
            credentials_error: None,
            access: None,
            steps: Vec::new(),
            stop_asked: false,
            wide: false,
            view: canvas::View::default(),
            search,
            refreshing: false,
            exporting: false,
            recorded: Vec::new(),
            active: None,
            turn: None,
            listening: None,
            stream_error: None,
            opens: 0,
            draft,
            query,
            log: ScrollHandle::new(),
            _subscriptions: subscriptions,
        };
        page.boot(cx);
        page.draft.focus(window, cx);
        page
    }

    fn boot(&mut self, cx: &mut Context<Self>) {
        cx.api(
            |client| async move {
                let status = assistant::credentials(&client).await?;
                if !status.configured {
                    return Ok((false, Vec::new(), None));
                }
                let recorded = assistant::conversations(&client).await.unwrap_or_default();
                Ok((true, recorded, Some(assistant::access(&client).await?)))
            },
            |this, answer: ApiResult<(bool, Vec<ConversationSummary>, Option<Access>)>, cx| {
                match answer {
                    Ok((configured, recorded, access)) => {
                        this.configured = Some(configured);
                        this.recorded = recorded;
                        this.access = access;
                    }
                    Err(error) => {
                        this.credentials_error = Some(humanize_error(&error, "Impossible de lire la configuration OpenRouter."));
                        this.configured = Some(false);
                    }
                }
                // Back from another screen: the conversation that was open is opened again.
                let last = AssistantState::global(cx).read(cx).last_open.clone();
                if let Some(id) = last.filter(|id| this.active.is_none() && this.rail(cx).iter().any(|row| &row.id == id)) {
                    this.open(id, cx);
                }
                cx.notify();
            },
        );
    }

    /// Whether messages may go to a model.
    fn ready(&self) -> bool {
        !self.live() || self.access.as_ref().is_some_and(|access| access.chosen() && access.enabled)
    }

    /// Whether the answer is also laid on the canvas: a model without the data lays no page.
    fn mirrors(&self) -> bool {
        self.access.as_ref().is_none_or(|access| access.level == DataAccess::Off)
    }

    fn choose(&mut self, level: DataAccess, window: &mut Window, cx: &mut Context<Self>) {
        cx.api_in(
            window,
            move |client| async move { assistant::set_access(&client, level, true).await },
            |this, answer, window, cx| {
                match answer {
                    Ok(access) => this.access = Some(access),
                    Err(error) => toast::error(humanize_error(&error, "Ce choix n'a pas pu être enregistré."), window, cx),
                }
                this.draft.focus(window, cx);
                cx.notify();
            },
        );
    }

    fn show_sent(&mut self, message_id: String, window: &mut Window, cx: &mut Context<Self>) {
        cx.api_in(
            window,
            move |client| async move { assistant::sent(&client, &message_id).await },
            |_, answer, window, cx| match answer {
                Ok(what) => sent::open(what, window, cx),
                Err(error) => toast::error(humanize_error(&error, "Impossible de lire ce qui a été envoyé."), window, cx),
            },
        );
    }

    /// The Stop button: the service stops asking the model, and the answer ends where it is.
    fn stop(&mut self, cx: &mut Context<Self>) {
        match thread::recorded_id(self.active.as_ref()).filter(|_| dev::scripted_answer().is_none()) {
            Some(id) => cx.api(move |client| async move { assistant::stop(&client, &id).await }, |_, _: ApiResult<()>, _| {}),
            None if self.live() && dev::scripted_answer().is_none() => self.stop_asked = true,
            None => {
                self.stop_listening();
                cx.notify();
            }
        }
    }

    fn live(&self) -> bool {
        self.configured == Some(true)
    }

    fn streaming(&self) -> bool {
        self.listening.is_some()
    }

    /// The list on the left: what the service keeps, or the demonstrations of this run.
    fn rail(&self, cx: &App) -> Vec<ConversationSummary> {
        if self.live() { self.recorded.clone() } else { AssistantState::global(cx).read(cx).demo.iter().map(Conversation::summary).collect() }
    }

    /// Stop listening to an answer. The service finishes writing it and keeps it: it is there
    /// when its conversation is opened again.
    fn stop_listening(&mut self) {
        self.listening = None;
        self.turn = None;
        self.stream_error = None;
        self.steps.clear();
        self.stop_asked = false;
    }

    /// A demonstration conversation changed: the copy that outlives this screen follows.
    fn keep_demo(&self, cx: &mut Context<Self>) {
        if let (false, Some(conversation)) = (self.live(), self.active.as_ref()) {
            AssistantState::global(cx).update(cx, |state, cx| state.keep_demo(conversation, cx));
        }
    }

    // ---- conversations -------------------------------------------------------------------------

    fn start_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stop_listening();
        self.opens += 1;
        self.active = None;
        AssistantState::global(cx).update(cx, |state, _| state.last_open = None);
        self.draft.clear(window, cx);
        self.draft.focus(window, cx);
        cx.notify();
    }

    fn open(&mut self, id: String, cx: &mut Context<Self>) {
        if self.active.as_ref().is_some_and(|open| open.id == id) {
            return;
        }
        self.stop_listening();
        self.opens += 1;
        AssistantState::global(cx).update(cx, |state, _| state.last_open = Some(id.clone()));
        if !self.live() {
            self.active = AssistantState::global(cx).read(cx).demo.iter().find(|kept| kept.id == id).cloned();
            self.log.scroll_to_bottom();
            cx.notify();
            return;
        }
        let asked = self.opens;
        cx.api(
            move |client| async move { assistant::conversation(&client, &id).await },
            move |this, answer, cx| {
                if this.opens != asked {
                    return;
                }
                // One that cannot be read (deleted from another window) leaves the screen empty.
                this.active = answer.ok();
                this.read_pictures(cx);
                this.log.scroll_to_bottom();
                cx.notify();
            },
        );
    }

    fn ask_delete(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let page = cx.entity();
        Confirm::new("Supprimer la conversation", "Cette conversation et ses canevas seront retirés de cet appareil.")
            .confirm_label("Supprimer")
            .danger()
            .open(window, cx, move |window, cx| {
                let id = id.clone();
                page.update(cx, |this, cx| this.delete(id, window, cx));
            });
    }

    fn delete(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let was_open = self.active.as_ref().is_some_and(|open| open.id == id);
        if was_open {
            self.stop_listening();
            self.opens += 1;
            self.active = None;
        }
        if !self.live() {
            AssistantState::global(cx).update(cx, |state, cx| {
                state.demo.retain(|kept| kept.id != id);
                cx.notify();
            });
            cx.notify();
            return;
        }
        cx.api_in(
            window,
            {
                let id = id.clone();
                move |client| async move { assistant::delete_conversation(&client, &id).await }
            },
            move |this, answer, window, cx| {
                match answer {
                    // Already gone is what was asked for.
                    Ok(()) => this.recorded.retain(|row| row.id != id),
                    Err(error) if error.is_not_found() => this.recorded.retain(|row| row.id != id),
                    Err(error) => toast::error(humanize_error(&error, "La conversation n'a pas pu être supprimée."), window, cx),
                }
                cx.notify();
            },
        );
        cx.notify();
    }

    // ---- sending -------------------------------------------------------------------------------

    fn send_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(prompt) = self.draft.trimmed(cx) else { return };
        if self.streaming() || !self.ready() {
            return;
        }
        self.draft.clear(window, cx);
        if self.live() { self.send_live(prompt, cx) } else { self.send_demo(&prompt, thread::STUB_REPLY, None, cx) }
    }

    fn suggest(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.streaming() || !self.ready() {
            return;
        }
        self.draft.clear(window, cx);
        if self.live() {
            let questions = if self.mirrors() { PLAIN_QUESTIONS } else { DATA_QUESTIONS };
            let Some((_, question)) = questions.get(index) else { return };
            self.send_live(question.to_string(), cx);
            return;
        }
        let Some(suggestion) = SUGGESTIONS.get(index) else { return };
        let (reply, artifact) = AssistantState::global(cx).update(cx, |state, _| thread::demo_turn(suggestion.id, &mut state.ids));
        self.send_demo(suggestion.prompt, reply, Some(artifact), cx);
    }

    fn send_demo(&mut self, prompt: &str, reply: &str, shown: Option<Artifact>, cx: &mut Context<Self>) {
        let now = thread::now();
        AssistantState::global(cx).update(cx, |state, _| {
            let conversation = self.active.get_or_insert_with(|| thread::empty(state.ids.next("conversation"), &now));
            thread::demo_exchange(conversation, prompt, reply, shown, &mut state.ids, &now);
        });
        self.keep_demo(cx);
        self.log.scroll_to_bottom();
        cx.notify();
    }

    fn send_live(&mut self, prompt: String, cx: &mut Context<Self>) {
        let state = AssistantState::global(cx);
        let request = ChatRequest { conversation_id: thread::recorded_id(self.active.as_ref()), message: prompt.clone(), model: state.read(cx).prefs.model() };
        let turn = state.update(cx, |state, _| thread::begin(&mut self.active, &prompt, &mut state.ids, &thread::now()));
        self.turn = Some(turn);
        self.stream_error = None;
        self.steps.clear();
        self.stop_asked = false;
        self.log.scroll_to_bottom();
        self.listening = Some(match dev::scripted_answer() {
            Some(text) => dev::play(text, request, cx),
            None => cx.api_stream(
                move |client, report| async move { assistant::stream_chat(&client, &request, report).await },
                Self::heard,
                Self::answered,
            ),
        });
        cx.notify();
    }

    /// One event of the answer being written.
    fn heard(&mut self, event: ChatEvent, cx: &mut Context<Self>) {
        let mirror = self.mirrors();
        let (Some(conversation), Some(turn)) = (self.active.as_mut(), self.turn.as_ref()) else { return };
        thread::apply(conversation, &event, turn, &thread::now(), mirror);
        match &event {
            // Recorded, or renamed: the conversation takes its place at the top of the list.
            ChatEvent::Start { conversation_id, .. } => {
                thread::list_first(&mut self.recorded, conversation);
                let id = conversation_id.clone();
                AssistantState::global(cx).update(cx, |state, _| state.last_open = Some(id));
                if std::mem::take(&mut self.stop_asked) {
                    self.stop(cx);
                }
            }
            ChatEvent::Done { .. } => thread::list_first(&mut self.recorded, conversation),
            ChatEvent::Error { message } => self.stream_error = Some(message.clone()),
            ChatEvent::Step { id, label, state } => thread::keep_step(&mut self.steps, id, label, *state),
            ChatEvent::Page { .. } => self.read_pictures(cx),
            ChatEvent::Delta { .. } => {}
        }
        self.log.scroll_to_bottom();
        cx.notify();
    }

    /// The answer is over, or could not start.
    fn answered(&mut self, result: ApiResult<()>, cx: &mut Context<Self>) {
        self.listening = None;
        self.turn = None;
        if let Err(error) = result {
            let reason = humanize_error(&error, "Impossible de joindre l'assistant.");
            let mirror = self.mirrors();
            if let Some(conversation) = self.active.as_mut() {
                thread::fail(conversation, &reason, mirror);
            }
            self.stream_error = Some(reason);
        }
        self.log.scroll_to_bottom();
        cx.notify();
    }

    // ---- the canvas ----------------------------------------------------------------------------

    /// What clicks on a page do.
    fn handlers(cx: &mut Context<Self>) -> canvas::Handlers {
        let (sorting, answering, saving, deciding) = (cx.entity(), cx.entity(), cx.entity(), cx.entity());
        canvas::Handlers {
            decide: Rc::new(move |(proposal, confirm): (String, bool), window, cx| {
                deciding.update(cx, |this, cx| this.decide(proposal, confirm, window, cx))
            }),
            spreadsheet: Rc::new(move |(source, columns, name): (String, Vec<String>, String), window, cx| {
                saving.update(cx, |this, cx| this.save_spreadsheet(source, columns, name, window, cx))
            }),
            copy: Rc::new(|text: String, window, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                toast::success("Texte copié.", window, cx);
            }),
            sort: Rc::new(move |(table, column): (String, usize), _, cx| {
                sorting.update(cx, |this, cx| {
                    // The first click sorts upwards, the next turns it round, the third puts
                    // the answer's own order back.
                    match this.view.sorted.get(&table) {
                        Some(&(at, false)) if at == column => this.view.sorted.insert(table, (column, true)),
                        Some(&(at, true)) if at == column => this.view.sorted.remove(&table),
                        _ => this.view.sorted.insert(table, (column, false)),
                    };
                    cx.notify();
                })
            }),
            answer: Rc::new(move |said: String, _, cx| {
                answering.update(cx, |this, cx| {
                    if this.live() && this.ready() && !this.streaming() {
                        this.send_live(said, cx);
                    }
                })
            }),
        }
    }

    /// Read the documents of the page shown that are not read yet.
    fn read_documents(&mut self, cx: &mut Context<Self>) {
        let Some(Artifact { body: ArtifactBody::Page(page), .. }) = self.active.as_ref().and_then(Conversation::active_artifact) else { return };
        let mut wanted = Vec::new();
        canvas::documents(&page.blocks, &mut wanted);
        wanted.retain(|sale| !self.view.documents.contains_key(sale));
        for sale in wanted {
            self.view.documents.insert(sale.clone(), None);
            let asked = sale.clone();
            cx.api(
                move |client| async move {
                    let pages = print::preview(&client, &asked).await.map_err(|error| match error {
                        print::PrintError::Service(error) => humanize_error(&error, "Ce document ne peut pas être affiché."),
                        print::PrintError::NoTemplate(kind) => {
                            format!("Aucun modèle de {} n'est défini. Créez-en un dans Modèles.", kind.label().to_lowercase())
                        }
                        print::PrintError::Draft => "Un brouillon n'a pas d'aperçu.".to_string(),
                    })?;
                    let shop = Shop::load(&client).await;
                    Ok::<_, String>(
                        pages
                            .iter()
                            .map(|page| canvas::Sheet { width: page.width as f32, height: page.height as f32, shapes: shop.shapes(page) })
                            .collect::<Vec<_>>(),
                    )
                },
                move |this, sheets, cx| {
                    this.view.documents.insert(sale, Some(sheets));
                    cx.notify();
                },
            );
        }
    }

    /// Save one table of the page as a spreadsheet, every row of it.
    fn save_spreadsheet(&mut self, source: String, columns: Vec<String>, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Artifact { id, body: ArtifactBody::Page(page), .. }) = self.active.as_ref().and_then(Conversation::active_artifact) else { return };
        let Some(listed) = page.table(&source).cloned() else { return };
        let id = id.clone();
        cx.api_in(
            window,
            move |client| async move {
                let table = if listed.row_count > listed.rows.len() as i64 { assistant::all_rows(&client, &id, &source).await? } else { listed };
                Ok(export::sheet(&table, &columns))
            },
            move |this, answer: ApiResult<Vec<u8>>, window, cx| match answer {
                Ok(bytes) => this.save(&format!("{name}.csv"), bytes, window, cx),
                Err(error) => toast::error(humanize_error(&error, "Le fichier n'a pas pu être préparé."), window, cx),
            },
        );
    }

    fn save(&mut self, name: &str, bytes: Vec<u8>, window: &mut Window, cx: &mut Context<Self>) {
        // What a file name cannot hold.
        let name: String = name.chars().map(|c| if c.is_control() || r#"/\:*?"<>|"#.contains(c) { '-' } else { c }).collect();
        cx.save_file(window, &name, bytes, |_, outcome, window, cx| match outcome {
            Ok(Some(path)) => toast::success(format!("Enregistré : {}", path.display()), window, cx),
            Ok(None) => {}
            Err(error) => toast::error(format!("Le fichier n'a pas pu être écrit : {error}"), window, cx),
        });
    }

    /// The page on the canvas as a PDF: saved where the user says, or opened to be printed.
    fn make_pdf(&mut self, print: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.exporting {
            return;
        }
        let Some(shown) = self.active.as_ref().and_then(Conversation::active_artifact).cloned() else { return };
        if !matches!(shown.body, ArtifactBody::Page(_) | ArtifactBody::Markdown(_)) {
            return;
        }
        self.exporting = true;
        cx.notify();
        let title = shown.title.clone();
        cx.api_in(
            window,
            move |client| async move {
                match &shown.body {
                    ArtifactBody::Page(page) => export::page_pdf(&client, &shown.id, &shown.title, page).await,
                    ArtifactBody::Markdown(text) => Ok(export::text_pdf(&client, &shown.title, text).await),
                    _ => unreachable!("only pages and texts are made into files"),
                }
            },
            move |this, answer: ApiResult<Vec<u8>>, window, cx| {
                this.exporting = false;
                match answer {
                    Ok(bytes) if print => match printing::write(&title, &bytes) {
                        Ok(path) => printing::open(&path, cx),
                        Err(error) => toast::error(format!("Le PDF ne peut pas être écrit sur ce poste : {error}"), window, cx),
                    },
                    Ok(bytes) => this.save(&format!("{title}.pdf"), bytes, window, cx),
                    Err(error) => toast::error(humanize_error(&error, "Le PDF n'a pas pu être préparé."), window, cx),
                }
                cx.notify();
            },
        );
    }

    /// Read the pictures of the page shown that are not read yet.
    fn read_pictures(&mut self, cx: &mut Context<Self>) {
        self.read_documents(cx);
        let Some(Artifact { body: ArtifactBody::Page(page), .. }) = self.active.as_ref().and_then(Conversation::active_artifact) else { return };
        let mut wanted = Vec::new();
        canvas::pictures(&page.blocks, &mut wanted);
        wanted.retain(|key| !self.view.pictures.contains_key(key));
        for key in wanted {
            // Marked as under way: asked once.
            self.view.pictures.insert(key.clone(), None);
            let asked = key.clone();
            cx.api(
                move |client| async move { assistant::picture(&client, &asked).await },
                move |this, answer, cx| {
                    this.view.pictures.insert(key, answer.ok().flatten().and_then(picture_from_bytes));
                    cx.notify();
                },
            );
        }
    }

    /// The person's answer to a proposal. Only this click runs it.
    fn decide(&mut self, proposal: String, confirm: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.view.deciding.is_some() {
            return;
        }
        self.view.deciding = Some(proposal.clone());
        cx.notify();
        cx.api_in(
            window,
            move |client| async move {
                if confirm { assistant::confirm_proposal(&client, &proposal).await } else { assistant::reject_proposal(&client, &proposal).await }
            },
            |this, answer, window, cx| {
                this.view.deciding = None;
                match answer {
                    Ok(decided) => {
                        if let Some(kept) = this.active.as_mut().and_then(|open| open.artifacts.iter_mut().find(|a| a.id == decided.id)) {
                            *kept = decided;
                        }
                    }
                    Err(error) => toast::error(humanize_error(&error, "La proposition n'a pas pu être traitée."), window, cx),
                }
                cx.notify();
            },
        );
    }

    /// Another page of this conversation that still waits for an answer.
    fn next_waiting(&self) -> Option<(usize, String)> {
        let open = self.active.as_ref()?;
        let shown = open.active_artifact().map(|a| a.id.as_str());
        let waiting: Vec<&Artifact> = open
            .artifacts
            .iter()
            .filter(|a| Some(a.id.as_str()) != shown && matches!(&a.body, ArtifactBody::Page(page) if page.waiting()))
            .collect();
        waiting.first().map(|first| (waiting.len(), first.id.clone()))
    }

    /// Read the page's figures again. No model is asked.
    fn refresh(&mut self, artifact_id: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.refreshing {
            return;
        }
        self.refreshing = true;
        cx.notify();
        cx.api_in(
            window,
            move |client| async move { assistant::refresh_page(&client, &artifact_id).await },
            |this, answer, window, cx| {
                this.refreshing = false;
                match answer {
                    Ok(fresh) => {
                        if let Some(kept) = this.active.as_mut().and_then(|open| open.artifacts.iter_mut().find(|a| a.id == fresh.id)) {
                            *kept = fresh;
                        }
                    }
                    Err(error) => toast::error(humanize_error(&error, "La page n'a pas pu être actualisée."), window, cx),
                }
                cx.notify();
            },
        );
    }

    fn show_artifact(&mut self, id: String, cx: &mut Context<Self>) {
        if let Some(conversation) = self.active.as_mut() {
            conversation.active_artifact_id = Some(id);
        }
        self.read_pictures(cx);
        self.keep_demo(cx);
        cx.notify();
    }

    fn answer_permission(&mut self, artifact_id: String, approved: bool, cx: &mut Context<Self>) {
        let Some(conversation) = self.active.as_mut() else { return };
        AssistantState::global(cx).update(cx, |state, _| thread::resolve_permission(conversation, &artifact_id, approved, &mut state.ids, &thread::now()));
        self.keep_demo(cx);
        self.log.scroll_to_bottom();
        cx.notify();
    }

    fn list_artifacts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let page = cx.entity();
        Modal::new("Documents et canevas").width(px(480.)).open(
            window,
            cx,
            move |_, cx| {
                let this = page.read(cx);
                let artifacts = this.active.as_ref().map(|open| open.artifacts.as_slice()).unwrap_or_default();
                if artifacts.is_empty() {
                    return element(div().h(px(160.)).child(
                        StateView::empty().compact().icon(IconName::Layers).title("Aucun artefact").body("Les tableaux, documents et demandes d'autorisation de cette conversation apparaîtront ici."),
                    ));
                }
                let shown = this.active.as_ref().and_then(Conversation::active_artifact).map(|artifact| artifact.id.clone());
                let rows = artifacts.iter().enumerate().map(|(index, artifact)| {
                    let (page, id) = (page.clone(), artifact.id.clone());
                    ListRow::new(("assistant-artifact", index), artifact.title.clone())
                        .icon(artifact_icon(&artifact.body))
                        .meta(thread::artifact_meta(artifact))
                        .selected(shown.as_deref() == Some(artifact.id.as_str()))
                        .on_click(move |_, window, cx| {
                            page.update(cx, |this, cx| this.show_artifact(id.clone(), cx));
                            close_modal(window, cx);
                        })
                });
                element(col().children(rows.collect::<Vec<_>>()))
            },
            |_, _| vec![element(Button::new("assistant-artifacts-close").label("Fermer").on_click(|_, window, cx| close_modal(window, cx)))],
        );
    }

    fn toggle_rail(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = AssistantState::global(cx);
        let mut prefs = state.read(cx).prefs.clone();
        prefs.rail_collapsed = !prefs.rail_collapsed;
        // The list folds either way; only remembering it for the next run can fail.
        if let Err(error) = state.update(cx, |state, cx| state.save(prefs, cx)) {
            toast::error(format!("Ce choix n'a pas pu être enregistré : {error}"), window, cx);
        }
    }

    // ---- drawing -------------------------------------------------------------------------------

    fn banner(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let m = cx.ui().m;
        let reason = self
            .credentials_error
            .clone()
            .unwrap_or_else(|| "Ajoutez une clé API pour parler au modèle. Les suggestions restent une démonstration du canevas.".to_string());
        div().flex_none().child(
            Alert::info().flush().title("OpenRouter non configuré").child(
                col().gap(m.space_1).items_start().child(reason).child(Button::new("assistant-open-settings").link().small().label("Ouvrir les paramètres").on_click(|_, _, cx| open_settings(cx))),
            ),
        )
    }

    fn history(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.ui().clone();
        let (c, m) = (theme.colors, theme.m);
        let new = IconButton::new("assistant-new", IconName::Plus)
            .title("Nouvelle conversation")
            .on_click(cx.listener(|this, _, window, cx| this.start_new(window, cx)));
        let fold = |title: &'static str| {
            IconButton::new("assistant-fold", IconName::PanelLeft).title(title).on_click(cx.listener(|this, _, window, cx| this.toggle_rail(window, cx)))
        };
        if AssistantState::global(cx).read(cx).prefs.rail_collapsed {
            return col()
                .flex_none()
                .w(m.sidebar_w_collapsed)
                .items_center()
                .gap(m.space_1)
                .py(m.space_2)
                .bg(c.bg_sidebar)
                .border_r_1()
                .border_color(c.border)
                .child(fold("Afficher l'historique"))
                .child(new)
                .into_any_element();
        }

        let all = self.rail(cx);
        let query = self.query.text(cx);
        let rows = thread::matching(&all, &query);
        let open = self.active.as_ref().map(|open| open.id.as_str());
        let now = Utc::now();
        let list: AnyElement = if rows.is_empty() {
            let (title, body) = if query.trim().is_empty() {
                ("Aucune conversation", "Écrivez un message ou choisissez une suggestion.")
            } else {
                ("Aucun résultat", "Aucun titre ne correspond.")
            };
            div().h(px(180.)).child(StateView::empty().compact().icon(IconName::Sparkles).title(title).body(body)).into_any_element()
        } else {
            col()
                .children(rows.into_iter().enumerate().map(|(index, row)| {
                    let (to_open, to_delete) = (row.id.clone(), row.id.clone());
                    ListRow::new(("assistant-conversation", index), row.title.clone())
                        .dense()
                        .icon(IconName::Sparkles)
                        .meta(thread::relative(&row.updated_at, now))
                        .selected(open == Some(row.id.as_str()))
                        .trailing(
                            IconButton::new(("assistant-delete", index), IconName::Trash).title("Supprimer").size(IconButtonSize::Xs).danger().on_click(cx.listener(
                                move |this, _, window, cx| {
                                    // The row under the button would open the conversation being deleted.
                                    cx.stop_propagation();
                                    this.ask_delete(to_delete.clone(), window, cx)
                                },
                            )),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| this.open(to_open.clone(), cx)))
                }))
                .into_any_element()
        };
        FilterRail::new("assistant-history", "Conversations")
            .action(new)
            .action(fold("Masquer l'historique"))
            .child(div().p(m.space_2).child(Input::new(&self.query).icon(IconName::Search).clearable()))
            .child(list)
            .into_any_element()
    }

    fn composer(&self, cx: &mut Context<Self>) -> AnyElement {
        if !self.ready() {
            return self.notice(cx);
        }
        let theme = cx.ui().clone();
        let (c, m) = (theme.colors, theme.m);
        let (page, stopping) = (cx.entity(), cx.entity());
        let composer = Composer::new("assistant-composer", &self.draft)
            .loading(self.streaming())
            .on_send(move |window, cx| page.update(cx, |this, cx| this.send_draft(window, cx)))
            .on_stop(move |_, cx| stopping.update(cx, |this, cx| this.stop(cx)));
        let level = self.access.as_ref().filter(|_| self.live()).map(|access| match access.level {
            DataAccess::Off => "Sans accès à vos données.",
            DataAccess::Protected => "Lit vos données ; noms et coordonnées restent sur ce poste.",
            DataAccess::Full => "Lit vos données telles quelles, noms et coordonnées compris.",
        });
        col()
            .w_full()
            .gap(m.space_1)
            .child(composer)
            .when_some(level, |this, level| {
                this.child(
                    row()
                        .gap(m.space_2)
                        .flex_wrap()
                        .fs(m.fs_xs)
                        .text_color(c.text_muted)
                        .child(level)
                        .child(Button::new("assistant-access").link().small().label("Changer").on_click(|_, _, cx| open_settings(cx))),
                )
            })
            .into_any_element()
    }

    /// In place of the field until messages may be sent: what leaves the PC, and the choice.
    fn notice(&self, cx: &mut Context<Self>) -> AnyElement {
        let m = cx.ui().m;
        if self.access.is_none() {
            return div().flex().justify_center().child(Spinner::new()).into_any_element();
        }
        let admin = AuthStore::global(cx).read(cx).is_admin();
        if self.access.as_ref().is_some_and(|access| access.chosen()) {
            let alert = Alert::info().title("Assistant désactivé").child("Un administrateur l'a désactivé sur ce poste.");
            return col()
                .w_full()
                .gap(m.space_2)
                .child(alert)
                .when(admin, |this| {
                    this.child(row().justify_end().child(Button::new("assistant-enable").label("Ouvrir les paramètres").on_click(|_, _, cx| open_settings(cx))))
                })
                .into_any_element();
        }
        let card = Alert::warning().title("Avant le premier message").child(
            col()
                .gap(m.space_2)
                .child("Vos messages et la suite de la conversation sont envoyés à OpenRouter, puis au fournisseur du modèle choisi. Seuls des fournisseurs qui ne gardent pas les échanges pour entraîner leurs modèles sont sollicités.")
                .child("Pour répondre sur votre atelier, l'assistant peut aussi lire vos clients, paiements et ventes. En mode protégé, les noms, téléphones, e-mails, adresses et notes sont remplacés par des repères avant l'envoi ; les montants, dates et références partent tels quels, comme ce que vous tapez vous-même."),
        );
        let choices: AnyElement = if admin {
            col()
                .w_full()
                .gap(m.space_2)
                .child(Button::new("assistant-access-protected").primary().full_width().label("Autoriser en mode protégé").on_click(cx.listener(|this, _, window, cx| this.choose(DataAccess::Protected, window, cx))))
                .child(Button::new("assistant-access-off").full_width().label("Discuter sans mes données").on_click(cx.listener(|this, _, window, cx| this.choose(DataAccess::Off, window, cx))))
                .into_any_element()
        } else {
            Alert::info().child("Un administrateur doit faire ce choix une première fois sur ce poste.").into_any_element()
        };
        col().w_full().gap(m.space_2).child(card).child(choices).into_any_element()
    }

    /// The exchange: an invitation while nothing was said, then the messages and the field.
    fn chat(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.ui().clone();
        let (c, m) = (theme.colors, theme.m);
        let pane = col().size_full().min_w_0().min_h_0().bg(c.bg_app);
        let messages = self.active.as_ref().map(|open| open.messages.as_slice()).unwrap_or_default();
        if messages.is_empty() {
            let lead = if self.live() && !self.ready() {
                "Les chiffres et les tableaux de l'atelier s'affichent à droite, une fois le choix ci-dessous fait."
            } else if !self.live() {
                "Recherche, documents, stock, atelier — l'assistant agira ici. Les suggestions ci-dessous montrent le canevas tant qu'aucune clé n'est configurée."
            } else if self.mirrors() {
                "Posez une question : le modèle répond ici, le canevas à droite."
            } else {
                "Posez une question sur l'atelier : les chiffres et les tableaux s'affichent à droite."
            };
            // (label, line under it)
            let offered: Vec<(&str, &str)> = if !self.live() {
                SUGGESTIONS.iter().map(|s| (s.label, s.description)).collect()
            } else if self.mirrors() {
                PLAIN_QUESTIONS.to_vec()
            } else {
                DATA_QUESTIONS.to_vec()
            };
            let suggestions: Vec<Div> = offered.into_iter().enumerate().map(|(index, (label, line))| {
                div().w_full().child(
                    TileButton::new(("assistant-suggestion", index), label)
                        .icon(IconName::Sparkles)
                        .description(line)
                        .on_click(cx.listener(move |this, _, window, cx| this.suggest(index, window, cx))),
                )
            })
            .collect();
            let ready = self.ready();
            return pane.child(
                div().id("assistant-welcome").size_full().overflow_y_scroll().child(
                    col()
                        .w_full()
                        .max_w(px(560.))
                        .mx_auto()
                        .items_center()
                        .gap(m.space_4)
                        .p(m.space_6)
                        .child(Heading::new("Comment puis-je aider ?").size(HeadingSize::Xl2))
                        .child(div().fs(m.fs_sm).text_color(c.text_muted).text_center().child(lead))
                        .child(self.composer(cx))
                        .when(ready, |this| this.child(col().w_full().bg(c.bg_surface).border_1().border_color(c.border).children(suggestions))),
                ),
            );
        }

        let streaming = self.streaming();
        let last = messages.len() - 1;
        let mut bubbles = Vec::with_capacity(messages.len());
        for (index, message) in messages.iter().enumerate() {
            let mine = message.role == Role::User;
            let who = row()
                .gap(m.space_1)
                .items_center()
                .when(mine, |this| this.flex_row_reverse())
                .fs_tight(m.fs_xs)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(c.text_muted)
                .child(Icon::new(if mine { IconName::User } else { IconName::Bot }).color(c.text_muted))
                .child(if mine { "VOUS" } else { "ASSISTANT" });
            let steps = (!mine && index == last && !self.steps.is_empty()).then(|| {
                Activity::new(self.steps.iter().map(|step| {
                    let state = match step.state {
                        StepState::Running => ActivityState::Running,
                        StepState::Done => ActivityState::Done,
                        StepState::Failed => ActivityState::Failed,
                    };
                    (step.label.clone(), state)
                }))
            });
            let body = div().px(m.space_3).py(m.space_2).fs(m.fs_md).text_color(c.text);
            let body = if mine {
                Some(body.bg(c.accent_soft).child(message.content.clone()))
            } else if message.content.is_empty() && streaming && index == last {
                self.steps.is_empty().then(|| body.bg(c.bg_surface).border_1().border_color(c.border_subtle).child(Spinner::new()))
            } else {
                Some(body.bg(c.bg_surface).border_1().border_color(c.border_subtle).child(
                    Prose::new(ElementId::Name(format!("assistant-message-{}", message.id).into()), message.content.clone()).compact().ask_before_web().on_link(canvas::follow),
                ))
            };
            let sent = (!mine && message.has_sent && self.live()).then(|| {
                let id = message.id.clone();
                let label = match message.cost_usd {
                    Some(cost) => format!("Ce qui a été envoyé · {}", sent::cost_in_dollars(cost)),
                    None => "Ce qui a été envoyé".to_string(),
                };
                row().child(
                    Button::new(("assistant-sent-open", index))
                        .link()
                        .small()
                        .label(label)
                        .on_click(cx.listener(move |this, _, window, cx| this.show_sent(id.clone(), window, cx))),
                )
            });
            bubbles.push(
                col()
                    .max_w(px(672.))
                    .gap(m.space_1)
                    .when(mine, |this| this.self_end().items_end())
                    .child(who)
                    .when_some(steps, |this, steps| this.child(steps))
                    .when_some(body, |this, body| this.child(body))
                    .when_some(sent, |this, sent| this.child(sent)),
            );
        }
        pane.child(
            div()
                .id("assistant-log")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.log)
                .child(col().p(m.space_4).gap(m.space_3).children(bubbles)),
        )
        .when_some(self.stream_error.clone(), |this, error| this.child(div().flex_none().px(m.space_4).py(m.space_2).fs(m.fs_sm).text_color(c.danger).child(error)))
        .child(div().flex_none().px(m.space_4).py(m.space_3).bg(c.bg_surface).border_t_1().border_color(c.border).child(self.composer(cx)))
    }

    /// What the assistant laid out: a page, a document, a request for permission.
    fn canvas(&self, cx: &mut Context<Self>) -> Div {
        let handlers = Self::handlers(cx);
        let theme = cx.ui().clone();
        let (c, m) = (theme.colors, theme.m);
        let artifact = self.active.as_ref().and_then(Conversation::active_artifact);
        let head = row()
            .flex_none()
            .h(m.toolbar_h)
            .px(m.space_3)
            .gap(m.space_2)
            .items_center()
            .bg(c.bg_toolbar)
            .border_b_1()
            .border_color(c.border)
            .child(div().flex_1().min_w_0().one_line().child(Heading::new(artifact.map_or("Canevas".to_string(), |shown| shown.title.clone())).size(HeadingSize::Sm).tone(Tone::Muted)))
            .when_some(artifact.and_then(|shown| match &shown.body {
                ArtifactBody::Page(page) => Some((shown.id.clone(), canvas::searchable(page), !page.sources.is_empty(), page.refreshed_at.clone())),
                _ => None,
            }), |head, (id, searchable, has_data, refreshed)| {
                head.when_some(refreshed, |head, at| {
                    head.child(div().flex_none().fs(m.fs_xs).text_color(c.text_muted).child(format!("Relu le {}", date_time(&at))))
                })
                .when(searchable, |head| head.child(div().w(px(200.)).child(Input::new(&self.search).icon(IconName::Search).clearable())))
                .when(has_data, |head| {
                    head.child(
                        IconButton::new("assistant-refresh", IconName::RefreshCw)
                            .title("Actualiser les chiffres (sans interroger le modèle)")
                            .disabled(self.refreshing)
                            .on_click(cx.listener(move |this, _, window, cx| this.refresh(id.clone(), window, cx))),
                    )
                })
            })
            .when(artifact.is_some_and(|shown| match &shown.body {
                // A page that only asks for a confirmation is nothing to print.
                ArtifactBody::Page(page) => !page.blocks.iter().all(|block| matches!(block, motodesk_client::assistant::page::Block::Proposal { .. })),
                ArtifactBody::Markdown(_) => true,
                _ => false,
            }), |head| {
                head.child(
                    IconButton::new("assistant-pdf", IconName::FileDown)
                        .title("Enregistrer en PDF")
                        .disabled(self.exporting)
                        .on_click(cx.listener(|this, _, window, cx| this.make_pdf(false, window, cx))),
                )
                .child(
                    IconButton::new("assistant-print", IconName::Printer)
                        .title("Imprimer (ouvre le PDF)")
                        .disabled(self.exporting)
                        .on_click(cx.listener(|this, _, window, cx| this.make_pdf(true, window, cx))),
                )
            })
            .child(
                IconButton::new("assistant-wide", if self.wide { IconName::Minimize2 } else { IconName::Maximize2 })
                    .title(if self.wide { "Revoir la conversation" } else { "Canevas en pleine largeur" })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.wide = !this.wide;
                        cx.notify();
                    })),
            )
            .child(
                IconButton::new("assistant-artifacts", IconName::Layers)
                    .title("Documents et canevas de la conversation")
                    .on_click(cx.listener(|this, _, window, cx| this.list_artifacts(window, cx))),
            );
        let page = |content: AnyElement| div().w_full().max_w(px(960.)).mx_auto().p(m.space_6).child(content).into_any_element();
        let body: AnyElement = match artifact.map(|shown| (shown.id.clone(), &shown.body)) {
            None => StateView::empty()
                .icon(IconName::LayoutTemplate)
                .title("Canevas vide")
                .body("L'assistant affichera ici ses pages : indicateurs, tableaux et documents.")
                .into_any_element(),
            Some((id, ArtifactBody::Page(shown))) => page(canvas::page(&id, shown, &self.view, &handlers, cx)),
            Some((id, ArtifactBody::Markdown(text))) => page(
                Prose::new(ElementId::Name(format!("assistant-canvas-{id}").into()), text.clone()).ask_before_web().on_link(canvas::follow).into_any_element(),
            ),
            Some((_, ArtifactBody::Table { columns, rows })) => {
                let cells = rows.clone();
                page(
                    DataTable::new("assistant-canvas-table", columns.iter().map(|label| Column::new(label.clone()).flex(1.)).collect(), rows.len(), move |row, column, _, _| {
                        div().one_line().child(cells.get(row).and_then(|cells| cells.get(column)).cloned().unwrap_or_default()).into_any_element()
                    })
                    .compact()
                    .auto_height()
                    .into_any_element(),
                )
            }
            Some((_, ArtifactBody::Kpis(items))) => page(
                row()
                    .items_stretch()
                    .gap(m.space_3)
                    .children(items.iter().map(|item| {
                        let tile = KpiTile::new(item.label.clone(), item.value.clone());
                        div().flex_1().min_w_0().child(match &item.hint {
                            Some(hint) => tile.hint(hint.clone()),
                            None => tile,
                        })
                    }))
                    .into_any_element(),
            ),
            Some((id, ArtifactBody::Permission { tool, summary, status })) => {
                let (tone, answered) = match status {
                    Permission::Pending => (Alert::warning(), None),
                    Permission::Approved => (Alert::success(), Some(Status::Success)),
                    Permission::Denied => (Alert::danger(), Some(Status::Danger)),
                };
                let answer = |approved: bool| {
                    let id = id.clone();
                    cx.listener(move |this: &mut Self, _: &ClickEvent, _: &mut Window, cx| this.answer_permission(id.clone(), approved, cx))
                };
                page(
                    col()
                        .max_w(px(520.))
                        .gap(m.space_4)
                        .child(tone.title("Autorisation requise").child(summary.clone()))
                        .child(InfoList::new(vec![InfoItem::new("Outil", Some(tool.clone())).mono(), InfoItem::new("État", Some(status.label()))]))
                        .child(match answered {
                            None => row()
                                .gap(m.space_2)
                                .justify_end()
                                .child(Button::new("assistant-permission-deny").label("Refuser").on_click(answer(false)))
                                .child(Button::new("assistant-permission-allow").primary().label("Autoriser").on_click(answer(true))),
                            Some(outcome) => row().child(Tag::new(status.label()).status(outcome).medium()),
                        })
                        .into_any_element(),
                )
            }
            Some((_, ArtifactBody::Question { prompt })) => page(Alert::info().title("Question").child(prompt.clone()).into_any_element()),
        };
        let waiting = self.next_waiting().map(|(count, id)| {
            let text = if count == 1 { "Une autre proposition attend votre réponse.".to_string() } else { format!("{count} autres propositions attendent votre réponse.") };
            row()
                .flex_none()
                .gap(m.space_3)
                .items_center()
                .px(m.space_3)
                .py(m.space_2)
                .bg(c.accent_soft)
                .fs(m.fs_sm)
                .child(div().flex_1().min_w_0().child(text))
                .child(Button::new("assistant-next-proposal").small().label("Voir").on_click(cx.listener(move |this, _, _, cx| this.show_artifact(id.clone(), cx))))
        });
        col()
            .size_full()
            .min_w_0()
            .min_h_0()
            .bg(c.bg_surface)
            .child(head)
            .when_some(waiting, |this, waiting| this.child(waiting))
            .child(div().id("assistant-canvas").flex_1().min_h_0().overflow_y_scroll().child(body))
    }
}

fn artifact_icon(body: &ArtifactBody) -> IconName {
    match body {
        ArtifactBody::Markdown(_) => IconName::FileText,
        ArtifactBody::Page(_) => IconName::LayoutDashboard,
        ArtifactBody::Table { .. } => IconName::Table,
        ArtifactBody::Kpis(_) => IconName::Gauge,
        ArtifactBody::Permission { .. } => IconName::Shield,
        ArtifactBody::Question { .. } => IconName::Info,
    }
}

impl Render for AssistantPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let m = cx.ui().m;
        let c = cx.ui().colors;
        // What the canvas has across, less its margins: the rail of the modules, the list of
        // conversations and, unless the canvas is wide, the conversation come off the window.
        let history = if AssistantState::global(cx).read(cx).prefs.rail_collapsed { m.sidebar_w_collapsed } else { px(240.) };
        let chat = if self.wide { px(0.) } else { px(400.) };
        let taken = m.sidebar_w_collapsed + history + chat + m.space_6 + m.space_6 + px(16.);
        self.view.room = f32::from(window.viewport_size().width - taken);
        if self.configured.is_none() {
            return col().size_full().bg(c.bg_app).child(StateView::loading());
        }
        let work: AnyElement = if self.wide {
            self.canvas(cx).into_any_element()
        } else {
            SplitPane::new("assistant-split", self.chat(cx), self.canvas(cx)).left_width(px(400.), px(300.)..px(720.)).into_any_element()
        };
        col()
            .size_full()
            .bg(c.bg_app)
            .when(!self.live(), |this| this.child(self.banner(cx)))
            .child(row().flex_1().min_h_0().items_stretch().child(self.history(cx)).child(div().flex_1().min_w_0().h_full().child(work)))
    }
}

/// Development only: an answer read from a file instead of asked of a model, to watch the
/// screen write one without a key or a network. `MOTODESK_DEV_ASSISTANT_REPLY=<markdown file>`.
/// Nothing is recorded by the service; the variable does not exist in a published version.
mod dev {
    use super::*;

    #[cfg(not(debug_assertions))]
    pub fn scripted_answer() -> Option<String> {
        None
    }

    #[cfg(debug_assertions)]
    pub fn scripted_answer() -> Option<String> {
        std::fs::read_to_string(std::env::var_os("MOTODESK_DEV_ASSISTANT_REPLY")?).ok()
    }

    /// The events the service would send for `text`, a few characters at a time.
    pub fn play(text: String, request: ChatRequest, cx: &mut Context<AssistantPage>) -> Task<()> {
        let conversation_id = request.conversation_id.unwrap_or_else(|| "dev-conversation".to_string());
        let mut events = vec![ChatEvent::Start { conversation_id, user_message_id: "dev-user".into(), assistant_message_id: "dev-assistant".into() }];
        let letters: Vec<char> = text.chars().collect();
        events.extend(letters.chunks(9).map(|piece| ChatEvent::Delta { text: piece.iter().collect() }));
        // An empty title keeps the one on screen, as the service's does for a conversation under way.
        events.push(ChatEvent::Done { title: String::new(), cost_usd: None });
        cx.spawn(async move |page, cx| {
            for event in events {
                cx.background_executor().timer(std::time::Duration::from_millis(45)).await;
                if page.update(cx, |page, cx| page.heard(event, cx)).is_err() {
                    return;
                }
            }
            let _ = page.update(cx, |page, cx| page.answered(Ok(()), cx));
        })
    }
}

// ---- menus ----------------------------------------------------------------------------------

impl AssistantPage {
    /// The menus of the title bar while this screen is shown.
    pub fn menus(&self, cx: &mut Context<Self>) -> Vec<MenuGroup> {
        let page = cx.entity();
        vec![MenuGroup::new(
            "Assistant",
            vec![
                MenuEntry::new("Nouvelle conversation", crate::menus::on(&page, |this, window, cx| this.start_new(window, cx))).icon(IconName::Plus).shortcut("Ctrl+N"),
                MenuEntry::new("Documents et canevas…", crate::menus::on(&page, |this, window, cx| this.list_artifacts(window, cx))).icon(IconName::Layers),
            ],
        )]
    }
}
