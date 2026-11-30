//! What the model may do during one answer: ask the data a question (`query`) and lay a page on
//! the canvas (`show_page`). A page holds no figure the model wrote: it points at the answers of
//! its questions, and the app fills it from them.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::access::DataAccess;
use super::actions::{self, Api, Asked, Change, Line, LineAsked, Proposal, Record, Target};
use super::catalog;
use super::mask::Vault;
use super::query::{self, QuerySpec, Table, MAX_LIMIT};
use crate::local_server::routes::vehicle_categories::Category;

const MAX_QUESTIONS: usize = 10;
const MAX_BLOCKS: usize = 20;
/// More points than these cannot be told apart in a chart.
const MAX_BARS: usize = 60;
const MAX_SLICES: usize = 12;
const MAX_TIMELINE: usize = 100;
/// The screens a link of a page may open.
const SCREENS: [&str; 13] = [
    "dashboard", "assistant", "clients", "atelier", "parc", "stock", "sales", "billing", "shared",
    "templates", "employees", "data", "settings",
];
/// How many rows of an answer the model reads.
const ROWS_FOR_MODEL: usize = 20;

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum Wanted {
    Heading {
        text: String,
    },
    Text {
        markdown: String,
    },
    Callout {
        #[serde(default)]
        tone: Tone,
        text: String,
    },
    Divider,
    Kpis {
        items: Vec<WantedKpi>,
    },
    Table {
        source: String,
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        columns: Vec<String>,
    },
    Chart {
        style: ChartStyle,
        source: String,
        #[serde(default)]
        title: Option<String>,
        label: String,
        value: String,
    },
    Card {
        source: String,
        #[serde(default)]
        row: usize,
        #[serde(default)]
        title: Option<String>,
    },
    Timeline {
        source: String,
        #[serde(default)]
        title: Option<String>,
        date: String,
        label: String,
        #[serde(default)]
        detail: Option<String>,
    },
    Links {
        items: Vec<Link>,
    },
    Image {
        /// The shop's logo, instead of a file of the shared folder.
        #[serde(default)]
        logo: bool,
        #[serde(default)]
        source: Option<String>,
        #[serde(default)]
        row: usize,
        #[serde(default)]
        caption: Option<String>,
    },
    Question {
        question: String,
        choices: Vec<String>,
    },
    /// An invoice, a quote or a credit note of the shop, as it looks.
    Document {
        source: String,
        #[serde(default)]
        row: usize,
    },
    Columns {
        columns: Vec<Vec<Wanted>>,
    },
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    #[default]
    Info,
    Success,
    Warning,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChartStyle {
    Bar,
    Line,
    Donut,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Link {
    pub label: String,
    /// `#/screen` or an `https://` address.
    pub target: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct WantedKpi {
    label: String,
    source: String,
    stat: Stat,
    #[serde(default)]
    column: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stat {
    Rows,
    Total,
    Average,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct WantedPage {
    title: String,
    blocks: Vec<Wanted>,
}

/// A block as the canvas draws it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Block {
    Heading { text: String },
    Text { markdown: String },
    Callout { tone: Tone, text: String },
    Divider,
    Kpis { items: Vec<Kpi> },
    Table { source: String, title: Option<String>, columns: Vec<String> },
    Chart { style: ChartStyle, source: String, title: Option<String>, label: String, value: String },
    /// One row of an answer, field by field.
    Card { source: String, row: usize, title: Option<String> },
    Timeline { source: String, title: Option<String>, date: String, label: String, detail: Option<String> },
    Links { items: Vec<Link> },
    /// `file`: a file of the shared folder, by identifier; without one, the shop's logo.
    Image { file: Option<String>, caption: Option<String> },
    Question { question: String, choices: Vec<String> },
    /// `sale`: the document, by identifier; `name`: its number.
    Document { sale: String, name: String },
    /// A change a person must confirm; never laid by `show_page`.
    Proposal {
        id: String,
        title: String,
        changes: Vec<Change>,
        /// `pending`, `applied`, `rejected` or `failed`.
        status: String,
        error: Option<String>,
        /// What was made or changed, once applied.
        record: Option<Record>,
    },
    Columns { columns: Vec<Vec<Block>> },
}

impl Block {
    /// The answers this block shows.
    fn sources<'a>(&'a self, into: &mut Vec<&'a str>) {
        match self {
            Block::Table { source, .. }
            | Block::Chart { source, .. }
            | Block::Card { source, .. }
            | Block::Timeline { source, .. } => into.push(source),
            Block::Kpis { items } => into.extend(items.iter().map(|item| item.source.as_str())),
            Block::Columns { columns } => columns.iter().flatten().for_each(|block| block.sources(into)),
            _ => {}
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kpi {
    pub label: String,
    /// `money` (cents) or `integer`.
    pub kind: String,
    pub value: i64,
    /// What it was computed from, to compute it again.
    pub source: String,
    pub stat: Stat,
    pub column: Option<String>,
}

/// An answered question, kept with the page that shows it so it can be asked again later.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Source {
    pub spec: QuerySpec,
    pub table: Table,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Page {
    pub title: String,
    pub blocks: Vec<Block>,
    pub sources: std::collections::BTreeMap<String, Source>,
    /// When its figures were last read again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refreshed_at: Option<String>,
}

/// A calculation without groups answers with one line: its figures are the cells themselves.
fn one_line(spec: &QuerySpec) -> bool {
    spec.group_by.is_empty() && !spec.totals.is_empty()
}

fn is_figure(kind: &str) -> bool {
    matches!(kind, "money" | "integer" | "number" | "quantity")
}

/// An indicator from an answer.
fn figure(source: &Source, stat: Stat, column: Option<&str>) -> Result<(String, i64), String> {
    let table = &source.table;
    let single = one_line(&source.spec);
    let figures: Vec<&str> = table.columns.iter().filter(|c| is_figure(&c.kind)).map(|c| c.name.as_str()).collect();
    // With one column of figures there is no doubt which is meant.
    let only = if figures.len() == 1 { figures.first().copied() } else { None };
    if stat == Stat::Rows {
        // Counting the lines of a count would say 1, whatever was counted.
        if single {
            let columns = figures.join(", ");
            return Err(format!("Cette source est un calcul d'une seule ligne : pour sa valeur, utilise stat \"total\" avec column ({columns})."));
        }
        return Ok(("integer".into(), table.row_count));
    }
    let name = column.or(only).ok_or_else(|| format!("`column` manque pour cet indicateur ({}).", figures.join(", ")))?;
    let at = table
        .columns
        .iter()
        .position(|column| column.name == name)
        .ok_or_else(|| format!("Colonne inconnue « {name} » ; colonnes : {}.", figures.join(", ")))?;
    let column = &table.columns[at];
    if single {
        return match table.rows.first().and_then(|row| row.get(at)) {
            Some(query::Cell::Number(value)) if is_figure(&column.kind) => Ok((column.kind.clone(), *value)),
            Some(query::Cell::Empty) if is_figure(&column.kind) => Ok((column.kind.clone(), 0)),
            _ => Err(format!("La colonne « {name} » n'est pas un nombre.")),
        };
    }
    let total = table.totals.get(at).copied().flatten().ok_or_else(|| format!("La colonne « {name} » ne s'additionne pas."))?;
    let value = match stat {
        Stat::Average if table.row_count == 0 => 0,
        Stat::Average => (total as f64 / table.row_count as f64).round() as i64,
        _ => total,
    };
    Ok((column.kind.clone(), value))
}

fn refresh_kpis(blocks: &mut [Block], sources: &std::collections::BTreeMap<String, Source>) {
    for block in blocks {
        match block {
            Block::Kpis { items } => {
                for item in items {
                    let Some(source) = sources.get(&item.source) else { continue };
                    if let Ok((_, value)) = figure(source, item.stat, item.column.as_deref()) {
                        item.value = value;
                    }
                }
            }
            Block::Columns { columns } => columns.iter_mut().for_each(|column| refresh_kpis(column, sources)),
            _ => {}
        }
    }
}

/// Ask a page's questions again. No model is asked anything.
pub async fn refresh(data_dir: &std::path::Path, page: &mut Page) -> Result<(), query::Refused> {
    for source in page.sources.values_mut() {
        source.table = query::run(data_dir, &source.spec).await?;
    }
    refresh_kpis(&mut page.blocks, &page.sources);
    page.refreshed_at = Some(chrono::Utc::now().to_rfc3339());
    Ok(())
}

struct Answered {
    handle: String,
    /// As the model wrote it, placeholders included.
    asked: QuerySpec,
    source: Source,
}

/// The data tools over one answer of the model.
pub struct Toolbox {
    data_dir: PathBuf,
    level: DataAccess,
    /// To read the records a proposal would change.
    api: Api,
    proposals: usize,
    /// The shop's vehicle categories, which the model is told of.
    pub categories: Vec<Category>,
    pub vault: Vault,
    answers: Vec<Answered>,
    /// The pages laid, as the model should remember them in later messages.
    pub notes: Vec<String>,
}

/// What one call did.
pub struct Outcome {
    /// What the model reads.
    pub reply: Value,
    pub page: Option<Page>,
    /// A change to keep, whose confirmation the page asks for.
    pub proposal: Option<Proposal>,
}

fn error(message: impl Into<String>) -> Outcome {
    Outcome { reply: json!({ "error": message.into(), "next": TRY_AGAIN }), page: None, proposal: None }
}

const MAX_PROPOSALS: usize = 5;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct WantedChange {
    action: String,
    #[serde(default)]
    target: Option<Value>,
    #[serde(default)]
    client: Option<Value>,
    #[serde(default)]
    vehicle: Option<Value>,
    #[serde(default)]
    fields: Map<String, Value>,
    #[serde(default)]
    lines: Vec<Map<String, Value>>,
}

/// Models write `null` for what they leave out; leaving it out is what is meant.
fn without_nulls(value: Value) -> Value {
    match value {
        Value::Object(fields) => Value::Object(
            fields.into_iter().filter(|(_, v)| !v.is_null()).map(|(k, v)| (k, without_nulls(v))).collect::<Map<_, _>>(),
        ),
        Value::Array(items) => Value::Array(items.into_iter().map(without_nulls).collect()),
        other => other,
    }
}

/// A question as models also write it: one condition where a list is expected, a number as text.
fn tidied(mut value: Value) -> Value {
    if let Value::Object(fields) = &mut value {
        for key in ["where", "columns", "group_by", "totals", "having", "sort"] {
            if let Some(one) = fields.get_mut(key) {
                if one.is_object() || one.is_string() {
                    *one = Value::Array(vec![one.take()]);
                }
            }
        }
        if let Some(limit) = fields.get("limit").and_then(Value::as_str).and_then(|t| t.trim().parse::<u64>().ok()) {
            fields.insert("limit".into(), json!(limit));
        }
    }
    value
}

/// Said with every refusal, so that the model puts its own call right rather than the person.
const TRY_AGAIN: &str = "Corrige l'appel et rappelle l'outil toi-même : la personne ne connaît pas ces noms, ne les lui demande pas.";

/// What to show while a tool runs.
pub fn step_label(name: &str, arguments: &str) -> String {
    match name {
        "query" => {
            let dataset = serde_json::from_str::<Value>(arguments)
                .ok()
                .and_then(|v| v.get("dataset").and_then(Value::as_str).and_then(catalog::dataset));
            match dataset {
                Some(dataset) => format!("Lecture : {}", dataset.label.to_lowercase()),
                None => "Lecture des données".to_string(),
            }
        }
        "show_page" => "Mise en page".to_string(),
        "propose" => "Préparation d'une proposition".to_string(),
        _ => "Outil inconnu".to_string(),
    }
}

/// The tools as the model is told about them, in this shop.
pub fn definitions(shop: &[Category]) -> Value {
    let filter = json!({
        "type": "object",
        "properties": {
            "field": { "type": "string" },
            "op": { "type": "string", "enum": ["eq", "ne", "gt", "ge", "lt", "le", "between", "contains", "in", "empty", "not_empty"] },
            "value": { "description": "Un montant en euros, une date AAAA-MM-JJ, un texte, true/false ; [début, fin] pour between ; une liste pour in." }
        },
        "required": ["field", "op"]
    });
    json!([
        {
            "type": "function",
            "function": {
                "name": "query",
                "description": format!(
                    "Pose une question aux données de l'atelier. Rend un identifiant (q1, q2…), le nombre de lignes, les sommes et les premières lignes. \
                     Sans group_by ni totals : une liste des colonnes demandées. Avec : un calcul. \
                     Pour compter : {{\"dataset\":\"clients\",\"totals\":[{{\"fn\":\"count\",\"name\":\"nombre\"}}]}}. Une date se regroupe par `date:month` ou `date:year`. \
                     Pour chercher un nom, utiliser contains sur le champ client. Les montants sont en euros.\nJeux de données :{}",
                    catalog::describe(shop)
                ),
                "parameters": {
                    "type": "object",
                    "properties": {
                        "dataset": { "type": "string", "enum": catalog::DATASETS.iter().map(|d| d.name).collect::<Vec<_>>() },
                        "where": { "type": "array", "items": filter },
                        "columns": { "type": "array", "items": { "type": "string" } },
                        "group_by": { "type": "array", "items": { "type": "string" } },
                        "totals": { "type": "array", "items": {
                            "type": "object",
                            "properties": {
                                "fn": { "type": "string", "enum": ["count", "sum", "average", "min", "max"] },
                                "field": { "type": "string" },
                                "name": { "type": "string", "description": "Nom de la colonne, en lettres, chiffres et _." }
                            },
                            "required": ["fn"]
                        } },
                        "having": { "type": "array", "items": filter, "description": "Conditions sur les totaux, désignés par leur `name`." },
                        "sort": { "type": "array", "items": {
                            "type": "object",
                            "properties": { "by": { "type": "string" }, "desc": { "type": "boolean" } },
                            "required": ["by"]
                        } },
                        "limit": { "type": "integer", "minimum": 1, "maximum": MAX_LIMIT }
                    },
                    "required": ["dataset"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "show_page",
                "description": "Affiche une page sur le canevas. Les chiffres, tableaux, graphiques et fiches viennent des réponses de query (source = q1…) : n'écris aucun chiffre toi-même dans les indicateurs, et ne les répète pas dans un bloc text. Une demande de précision (« ajoute le téléphone ») se traite par une nouvelle question qui rend un seul tableau complet.\n\
Blocs, chacun avec son `type` :\n\
- heading {text} ; text {markdown} ; callout {tone: info|success|warning, text} ; divider\n\
- kpis {items: [{label, source, stat: rows|total|average, column}]} (rows : nombre de lignes ; total : somme d'une colonne ; average : cette somme par ligne)\n\
- table {source, title?, columns?}\n\
- chart {style: bar|line|donut, source, title?, label: colonne des noms, value: colonne des nombres} (une évolution : group_by date:month puis style line ou bar)\n\
- card {source, row?, title?} : une ligne détaillée, avec un bouton pour ouvrir la fiche\n\
- timeline {source, title?, date, label, detail?} : des événements dans le temps\n\
- links {items: [{label, target}]} : target = #/clients, #/sales, #/stock, #/atelier, #/billing… ou https://…\n\
- image {logo: true} ou image {source: une question sur shared_files, row?, caption?}\n\
- question {question, choices} : pour faire préciser une demande ambiguë, 2 à 6 réponses cliquables\n\
- document {source: une question sur sales avec le champ reference, row?} : l'aperçu d'une facture, d'un devis ou d'un avoir\n\
- columns {columns: [[blocs], [blocs]]} : côte à côte",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "title": { "type": "string" },
                        "blocks": { "type": "array", "items": {
                            "type": "object",
                            "properties": { "type": { "type": "string", "enum": [
                                "heading", "text", "callout", "divider", "kpis", "table", "chart", "card",
                                "timeline", "links", "image", "question", "document", "columns"
                            ] } },
                            "required": ["type"]
                        } }
                    },
                    "required": ["title", "blocks"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "propose",
                "description": actions::describe(shop),
                "parameters": {
                    "type": "object",
                    "properties": {
                        "action": { "type": "string", "enum": [
                            "create_client", "update_client", "create_vehicle", "update_vehicle", "create_product",
                            "update_product", "stock_movement", "create_order", "update_order", "create_quote"
                        ] },
                        "target": {},
                        "client": {},
                        "vehicle": {},
                        "fields": { "type": "object" },
                        "lines": { "type": "array", "items": { "type": "object" } }
                    },
                    "required": ["action"]
                }
            }
        }
    ])
}

impl Toolbox {
    pub fn new(data_dir: PathBuf, level: DataAccess, vault: Vault, api: Api, categories: Vec<Category>) -> Self {
        Self { data_dir, level, api, categories, proposals: 0, vault, answers: Vec::new(), notes: Vec::new() }
    }

    /// Whether the model is offered the tools at all. The placeholders of earlier answers are
    /// turned back into their values either way.
    pub fn offered(&self) -> bool {
        self.level != DataAccess::Off
    }

    pub async fn run(&mut self, name: &str, arguments: &str) -> Outcome {
        let arguments = match serde_json::from_str::<Value>(if arguments.trim().is_empty() { "{}" } else { arguments }) {
            Ok(value) => without_nulls(value),
            Err(e) => return error(format!("Arguments illisibles (JSON) : {e}.")),
        };
        match name {
            "query" => self.query(arguments).await,
            "show_page" => self.show_page(arguments),
            "propose" => self.propose(arguments).await,
            _ => error(format!("Outil inconnu : {name}.")),
        }
    }

    async fn query(&mut self, arguments: Value) -> Outcome {
        if self.answers.len() >= MAX_QUESTIONS {
            return error("Trop de questions dans une même réponse.");
        }
        let asked: QuerySpec = match serde_json::from_value(tidied(arguments)) {
            Ok(spec) => query::completed(&spec),
            Err(e) => {
                return error(format!(
                    "Question mal formée : {e}. Exemple : {{\"dataset\":\"clients\",\"totals\":[{{\"fn\":\"count\",\"name\":\"nombre\"}}]}}."
                ))
            }
        };
        let spec = self.vault.unmask(&asked);
        let table = match query::run(&self.data_dir, &spec).await {
            Ok(table) => table,
            Err(refused) => return error(refused.0),
        };
        let handle = format!("q{}", self.answers.len() + 1);
        let mut reply = self.vault.summary_for_model(&table, self.level != DataAccess::Full, ROWS_FOR_MODEL);
        reply["source"] = json!(handle);
        self.answers.push(Answered { handle, asked, source: Source { spec, table } });
        Outcome { reply, page: None, proposal: None }
    }

    /// The record a reference of the model points at: `[client 3]`, or a row of an answer.
    fn target(&self, reference: &Value, kind: &str) -> Result<Target, String> {
        if let Some(token) = reference.as_str() {
            return match self.vault.client(token) {
                Some((id, label)) if kind == "client" => Ok(Target { id, label }),
                _ => Err(format!("Référence inconnue « {token} » : lis la fiche avec query et désigne-la par {{source, row}}.")),
            };
        }
        let source = reference.get("source").and_then(Value::as_str).unwrap_or_default();
        let row = reference.get("row").and_then(Value::as_u64).unwrap_or(0) as usize;
        let table = &self.answered(source)?.source.table;
        let at = table
            .columns
            .iter()
            .position(|c| c.kind == kind)
            .ok_or_else(|| format!("{source} n'a pas de colonne « {kind} » : pose une question qui la contient."))?;
        match table.rows.get(row).and_then(|cells| cells.get(at)) {
            Some(query::Cell::Record { id, label }) => Ok(Target { id: id.clone(), label: label.clone() }),
            _ => Err(format!("{source} n'a pas de « {kind} » à la ligne {row}.")),
        }
    }

    fn asked(&self, wanted: WantedChange) -> Result<Asked, String> {
        let kind = match wanted.action.as_str() {
            "update_client" => "client",
            "update_vehicle" => "vehicle",
            "update_product" | "stock_movement" => "product",
            "update_order" => "order",
            _ => "",
        };
        let optional = |reference: &Option<Value>, kind: &str| {
            reference.as_ref().map(|r| self.target(r, kind)).transpose()
        };
        let mut fields = Value::Object(wanted.fields);
        self.vault.reveal_value(&mut fields);
        let mut lines = Vec::new();
        for mut line in wanted.lines {
            let product = line.remove("product");
            let mut rest = Value::Object(line);
            self.vault.reveal_value(&mut rest);
            let asked: LineAsked = serde_json::from_value(rest).map_err(|e| format!("Ligne mal formée : {e}."))?;
            lines.push(Line { product: optional(&product, "product")?, asked });
        }
        Ok(Asked {
            target: if kind.is_empty() { None } else { optional(&wanted.target, kind)? },
            client: optional(&wanted.client, "client")?,
            vehicle: optional(&wanted.vehicle, "vehicle")?,
            action: wanted.action,
            fields: fields.as_object().cloned().unwrap_or_default(),
            lines,
        })
    }

    async fn propose(&mut self, arguments: Value) -> Outcome {
        if self.proposals >= MAX_PROPOSALS {
            return error("Trop de propositions dans une même réponse.");
        }
        let wanted: WantedChange = match serde_json::from_value(arguments) {
            Ok(wanted) => wanted,
            Err(e) => return error(format!("Proposition mal formée : {e}.")),
        };
        let asked = match self.asked(wanted) {
            Ok(asked) => asked,
            Err(why) => return error(why),
        };
        let proposal = match actions::propose(&self.api, asked).await {
            Ok(proposal) => proposal,
            Err(why) => return error(why),
        };
        self.proposals += 1;
        let block = Block::Proposal {
            id: proposal.id.clone(),
            title: proposal.title.clone(),
            changes: proposal.changes.clone(),
            status: "pending".into(),
            error: None,
            record: None,
        };
        let page = Page { title: proposal.title.clone(), blocks: vec![block], sources: Default::default(), refreshed_at: None };
        let reply = json!({
            "ok": true,
            "status": "Proposition affichée : rien n'est écrit tant que la personne n'a pas confirmé.",
        });
        Outcome { reply, page: Some(page), proposal: Some(proposal) }
    }

    fn answered(&self, handle: &str) -> Result<&Answered, String> {
        self.answers
            .iter()
            .find(|a| a.handle == handle)
            .ok_or_else(|| format!("Source inconnue « {handle} » : pose d'abord la question avec query."))
    }

    fn kpi(&self, wanted: &WantedKpi) -> Result<Kpi, String> {
        let source = &self.answered(&wanted.source)?.source;
        let (kind, value) = figure(source, wanted.stat, wanted.column.as_deref())?;
        Ok(Kpi {
            label: self.vault.reveal(&wanted.label),
            kind,
            value,
            source: wanted.source.clone(),
            stat: wanted.stat,
            column: wanted.column.clone(),
        })
    }

    /// The position of a column of an answer.
    fn column(table: &Table, source: &str, name: &str) -> Result<usize, String> {
        table
            .columns
            .iter()
            .position(|c| c.name == name)
            .ok_or_else(|| format!("Colonne inconnue « {name} » dans {source}."))
    }

    fn block(&self, wanted: Wanted, nested: bool) -> Result<Block, String> {
        let titled = |title: Option<String>| title.map(|t| self.vault.reveal(&t));
        Ok(match wanted {
            Wanted::Heading { text } => Block::Heading { text: self.vault.reveal(&text) },
            Wanted::Text { markdown } => Block::Text { markdown: self.vault.reveal(&markdown) },
            Wanted::Callout { tone, text } => Block::Callout { tone, text: self.vault.reveal(&text) },
            Wanted::Divider => Block::Divider,
            Wanted::Kpis { items } => {
                if items.is_empty() || items.len() > 6 {
                    return Err("Une rangée d'indicateurs en compte de 1 à 6.".into());
                }
                Block::Kpis { items: items.iter().map(|item| self.kpi(item)).collect::<Result<_, _>>()? }
            }
            Wanted::Table { source, title, mut columns } => {
                let table = &self.answered(&source)?.source.table;
                if columns.is_empty() {
                    columns = table.columns.iter().map(|c| c.name.clone()).collect();
                }
                for name in &columns {
                    Self::column(table, &source, name)?;
                }
                Block::Table { source, title: titled(title), columns }
            }
            Wanted::Chart { style, source, title, label, value } => {
                let table = &self.answered(&source)?.source.table;
                Self::column(table, &source, &label)?;
                let at = Self::column(table, &source, &value)?;
                if !matches!(table.columns[at].kind.as_str(), "money" | "integer" | "quantity" | "number") {
                    return Err(format!("Un graphique trace des nombres : « {value} » n'en est pas."));
                }
                let most = if style == ChartStyle::Donut { MAX_SLICES } else { MAX_BARS };
                if table.rows.is_empty() || table.rows.len() > most {
                    return Err(format!("Ce graphique trace de 1 à {most} points, {source} en a {} : regroupe ou limite la question.", table.rows.len()));
                }
                Block::Chart { style, source, title: titled(title), label, value }
            }
            Wanted::Card { source, row, title } => {
                let table = &self.answered(&source)?.source.table;
                if row >= table.rows.len() {
                    return Err(format!("{source} n'a pas de ligne {row}."));
                }
                Block::Card { source, row, title: titled(title) }
            }
            Wanted::Timeline { source, title, date, label, detail } => {
                let table = &self.answered(&source)?.source.table;
                let at = Self::column(table, &source, &date)?;
                if table.columns[at].kind != "date" {
                    return Err(format!("« {date} » n'est pas une date."));
                }
                Self::column(table, &source, &label)?;
                if let Some(detail) = &detail {
                    Self::column(table, &source, detail)?;
                }
                if table.rows.len() > MAX_TIMELINE {
                    return Err(format!("Une chronologie compte au plus {MAX_TIMELINE} entrées : limite la question."));
                }
                Block::Timeline { source, title: titled(title), date, label, detail }
            }
            Wanted::Links { items } => {
                if items.is_empty() || items.len() > 8 {
                    return Err("De 1 à 8 liens.".into());
                }
                for item in &items {
                    let screen = item.target.strip_prefix("#/").is_some_and(|id| SCREENS.contains(&id));
                    if !screen && !item.target.starts_with("https://") {
                        return Err(format!("Un lien mène à un écran (#/{}) ou à une adresse https://.", SCREENS.join(", #/")));
                    }
                }
                Block::Links {
                    items: items.into_iter().map(|l| Link { label: self.vault.reveal(&l.label), target: l.target }).collect(),
                }
            }
            Wanted::Image { logo, source, row, caption } => {
                let file = match (logo, source) {
                    (true, _) => None,
                    (false, Some(source)) => {
                        let table = &self.answered(&source)?.source.table;
                        let at = table
                            .columns
                            .iter()
                            .position(|c| c.kind == "file")
                            .ok_or_else(|| format!("{source} n'a pas de colonne de fichiers (jeu shared_files)."))?;
                        match table.rows.get(row).and_then(|cells| cells.get(at)) {
                            Some(query::Cell::Record { id, .. }) => Some(id.clone()),
                            _ => return Err(format!("{source} n'a pas de fichier à la ligne {row}.")),
                        }
                    }
                    (false, None) => return Err("Une image est le logo (`logo`: true) ou un fichier (`source`).".into()),
                };
                Block::Image { file, caption: titled(caption) }
            }
            Wanted::Question { question, choices } => {
                if !(2..=6).contains(&choices.len()) {
                    return Err("Une question propose de 2 à 6 réponses.".into());
                }
                Block::Question {
                    question: self.vault.reveal(&question),
                    choices: choices.iter().map(|c| self.vault.reveal(c)).collect(),
                }
            }
            Wanted::Document { source, row } => {
                let table = &self.answered(&source)?.source.table;
                let at = table
                    .columns
                    .iter()
                    .position(|c| c.kind == "sale")
                    .ok_or_else(|| format!("{source} n'a pas de colonne de documents (jeu sales, champ reference)."))?;
                match table.rows.get(row).and_then(|cells| cells.get(at)) {
                    Some(query::Cell::Record { id, label }) => Block::Document { sale: id.clone(), name: label.clone() },
                    _ => return Err(format!("{source} n'a pas de document à la ligne {row}.")),
                }
            }
            Wanted::Columns { columns } => {
                if nested || !(2..=3).contains(&columns.len()) {
                    return Err("`columns` met 2 ou 3 colonnes côte à côte, sans autres colonnes à l'intérieur.".into());
                }
                Block::Columns {
                    columns: columns
                        .into_iter()
                        .map(|column| column.into_iter().map(|b| self.block(b, true)).collect::<Result<Vec<_>, _>>())
                        .collect::<Result<_, _>>()?,
                }
            }
        })
    }

    /// The last answer read, laid out by the application itself: for a model that read the data
    /// and then said nothing.
    pub fn result_page(&mut self) -> Option<Page> {
        let answered = self.answers.last()?;
        let (handle, source) = (answered.handle.clone(), answered.source.clone());
        let table = &source.table;
        let figures: Vec<Kpi> = if one_line(&source.spec) {
            table
                .columns
                .iter()
                .filter(|column| is_figure(&column.kind))
                .take(6)
                .filter_map(|column| {
                    let (kind, value) = figure(&source, Stat::Total, Some(&column.name)).ok()?;
                    Some(Kpi {
                        label: column.label.clone(),
                        kind,
                        value,
                        source: handle.clone(),
                        stat: Stat::Total,
                        column: Some(column.name.clone()),
                    })
                })
                .collect()
        } else {
            Vec::new()
        };
        let block = if figures.is_empty() {
            let columns = table.columns.iter().map(|column| column.name.clone()).collect();
            Block::Table { source: handle.clone(), title: None, columns }
        } else {
            Block::Kpis { items: figures }
        };
        let title = table.description.clone();
        let asked = serde_json::to_string(&answered.asked).unwrap_or_default();
        self.notes.push(format!("[Page affichée par l'application ; question : {asked}]"));
        Some(Page {
            title,
            blocks: vec![block],
            sources: [(handle, source)].into(),
            refreshed_at: None,
        })
    }

    fn show_page(&mut self, arguments: Value) -> Outcome {
        let wanted: WantedPage = match serde_json::from_value(arguments) {
            Ok(page) => page,
            Err(e) => return error(format!("Page mal formée : {e}.")),
        };
        if wanted.blocks.is_empty() || wanted.blocks.len() > MAX_BLOCKS {
            return error(format!("Une page compte de 1 à {MAX_BLOCKS} blocs."));
        }
        let written_title = wanted.title.clone();
        let blocks = match wanted.blocks.into_iter().map(|b| self.block(b, false)).collect::<Result<Vec<_>, _>>() {
            Ok(blocks) => blocks,
            Err(why) => return error(why),
        };
        let mut used = Vec::new();
        blocks.iter().for_each(|block| block.sources(&mut used));
        let sources = self
            .answers
            .iter()
            .filter(|a| used.contains(&a.handle.as_str()))
            .map(|a| (a.handle.clone(), a.source.clone()))
            .collect();
        let questions: Vec<String> = self
            .answers
            .iter()
            .filter_map(|a| serde_json::to_string(&a.asked).ok())
            .collect();
        self.notes.push(format!("[Page affichée « {written_title} » ; questions : {}]", questions.join(" ; ")));
        let page = Page { title: self.vault.reveal(&written_title), blocks, sources, refreshed_at: None };
        Outcome { reply: json!({ "ok": true }), page: Some(page), proposal: None }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Words a programming language keeps for itself. A provider that turns the tools into code
    /// renames a parameter called by one, and may rewrite the other names with it: `as` once made
    /// `dataset` come back as `datas1et`.
    const RESERVED: [&str; 48] = [
        "and", "as", "assert", "async", "await", "break", "case", "catch", "class", "const", "continue", "def", "default",
        "del", "delete", "do", "elif", "else", "enum", "except", "export", "finally", "for", "from", "function", "global",
        "if", "import", "in", "is", "lambda", "let", "new", "nonlocal", "not", "or", "pass", "raise", "return", "static",
        "super", "switch", "this", "try", "var", "while", "with", "yield",
    ];

    fn parameter_names<'a>(schema: &'a Value, into: &mut Vec<&'a str>) {
        match schema {
            Value::Object(fields) => {
                if let Some(properties) = fields.get("properties").and_then(Value::as_object) {
                    into.extend(properties.keys().map(String::as_str));
                }
                fields.values().for_each(|value| parameter_names(value, into));
            }
            Value::Array(items) => items.iter().for_each(|value| parameter_names(value, into)),
            _ => {}
        }
    }

    #[test]
    fn no_parameter_of_a_tool_is_a_reserved_word() {
        let tools = definitions(&crate::local_server::routes::vehicle_categories::defaults());
        let mut names = Vec::new();
        parameter_names(&tools, &mut names);
        assert!(names.contains(&"dataset") && names.contains(&"name"), "{names:?}");
        let reserved: Vec<&&str> = names.iter().filter(|name| RESERVED.contains(name)).collect();
        assert!(reserved.is_empty(), "{reserved:?}");
    }
}
