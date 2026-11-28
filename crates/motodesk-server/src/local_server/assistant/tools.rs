//! What the model may do during one answer: ask the data a question (`query`) and lay a page on
//! the canvas (`show_page`). A page holds no figure the model wrote: it points at the answers of
//! its questions, and the app fills it from them.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::access::DataAccess;
use super::catalog;
use super::mask::Vault;
use super::query::{self, QuerySpec, Table, MAX_LIMIT};

const MAX_QUESTIONS: usize = 10;
const MAX_BLOCKS: usize = 20;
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
    Kpis { items: Vec<Kpi> },
    Table { source: String, title: Option<String>, columns: Vec<String> },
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
}

fn error(message: impl Into<String>) -> Outcome {
    Outcome { reply: json!({ "error": message.into() }), page: None }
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
        _ => "Outil inconnu".to_string(),
    }
}

/// The tools as the model is told about them.
pub fn definitions() -> Value {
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
                     Sans group_by ni totals : une liste des colonnes demandées. Avec : un calcul. Une date se regroupe par `date:month` ou `date:year`. \
                     Pour chercher un nom, utiliser contains sur le champ client. Les montants sont en euros.\nJeux de données :{}",
                    catalog::describe()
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
                                "as": { "type": "string", "description": "Nom de la colonne, en lettres, chiffres et _." }
                            },
                            "required": ["fn", "as"]
                        } },
                        "having": { "type": "array", "items": filter, "description": "Conditions sur les totaux, nommés par leur `as`." },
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
                "description": "Affiche une page sur le canevas. Les tableaux et les chiffres viennent des réponses de query (source = q1…) : n'écris aucun chiffre toi-même dans les indicateurs, et ne les répète pas dans un bloc text. \
                     Une demande de précision (« ajoute le téléphone ») se traite par une nouvelle question qui rend un seul tableau complet.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "title": { "type": "string" },
                        "blocks": { "type": "array", "items": { "anyOf": [
                            { "type": "object", "properties": { "type": { "const": "heading" }, "text": { "type": "string" } }, "required": ["type", "text"] },
                            { "type": "object", "properties": { "type": { "const": "text" }, "markdown": { "type": "string" } }, "required": ["type", "markdown"] },
                            { "type": "object", "properties": { "type": { "const": "kpis" }, "items": { "type": "array", "items": {
                                "type": "object",
                                "properties": {
                                    "label": { "type": "string" },
                                    "source": { "type": "string" },
                                    "stat": { "type": "string", "enum": ["rows", "total", "average"], "description": "rows : nombre de lignes ; total : somme d'une colonne ; average : cette somme divisée par le nombre de lignes." },
                                    "column": { "type": "string" }
                                },
                                "required": ["label", "source", "stat"]
                            } } }, "required": ["type", "items"] },
                            { "type": "object", "properties": {
                                "type": { "const": "table" },
                                "source": { "type": "string" },
                                "title": { "type": "string" },
                                "columns": { "type": "array", "items": { "type": "string" } }
                            }, "required": ["type", "source"] }
                        ] } }
                    },
                    "required": ["title", "blocks"]
                }
            }
        }
    ])
}

impl Toolbox {
    pub fn new(data_dir: PathBuf, level: DataAccess, vault: Vault) -> Self {
        Self { data_dir, level, vault, answers: Vec::new(), notes: Vec::new() }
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
            _ => error(format!("Outil inconnu : {name}.")),
        }
    }

    async fn query(&mut self, arguments: Value) -> Outcome {
        if self.answers.len() >= MAX_QUESTIONS {
            return error("Trop de questions dans une même réponse.");
        }
        let asked: QuerySpec = match serde_json::from_value(arguments) {
            Ok(spec) => spec,
            Err(e) => return error(format!("Question mal formée : {e}.")),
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
        Outcome { reply, page: None }
    }

    fn answered(&self, handle: &str) -> Result<&Answered, String> {
        self.answers
            .iter()
            .find(|a| a.handle == handle)
            .ok_or_else(|| format!("Source inconnue « {handle} » : pose d'abord la question avec query."))
    }

    fn kpi(&self, wanted: &WantedKpi) -> Result<Kpi, String> {
        let table = &self.answered(&wanted.source)?.source.table;
        let label = self.vault.reveal(&wanted.label);
        let kpi = |kind: &str, value: i64| Kpi {
            label: label.clone(),
            kind: kind.to_string(),
            value,
            source: wanted.source.clone(),
            stat: wanted.stat,
            column: wanted.column.clone(),
        };
        if wanted.stat == Stat::Rows {
            return Ok(kpi("integer", table.row_count));
        }
        let name = wanted.column.as_deref().ok_or("`column` manque pour cet indicateur.")?;
        let (column, total) = table
            .columns
            .iter()
            .zip(&table.totals)
            .find(|(column, _)| column.name == name)
            .ok_or_else(|| format!("Colonne inconnue « {name} »."))?;
        let total = total.ok_or_else(|| format!("La colonne « {name} » ne s'additionne pas."))?;
        let value = match wanted.stat {
            Stat::Average if table.row_count == 0 => 0,
            Stat::Average => (total as f64 / table.row_count as f64).round() as i64,
            _ => total,
        };
        Ok(kpi(&column.kind, value))
    }

    fn block(&self, wanted: Wanted) -> Result<Block, String> {
        Ok(match wanted {
            Wanted::Heading { text } => Block::Heading { text: self.vault.reveal(&text) },
            Wanted::Text { markdown } => Block::Text { markdown: self.vault.reveal(&markdown) },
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
                if let Some(unknown) = columns.iter().find(|name| !table.columns.iter().any(|c| &c.name == *name)) {
                    return Err(format!("Colonne inconnue « {unknown} » dans {source}."));
                }
                Block::Table { source, title: title.map(|t| self.vault.reveal(&t)), columns }
            }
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
        let blocks = match wanted.blocks.into_iter().map(|b| self.block(b)).collect::<Result<Vec<_>, _>>() {
            Ok(blocks) => blocks,
            Err(why) => return error(why),
        };
        let used: Vec<&str> = blocks
            .iter()
            .flat_map(|block| match block {
                Block::Table { source, .. } => vec![source.as_str()],
                Block::Kpis { items } => items.iter().map(|item| item.source.as_str()).collect(),
                _ => Vec::new(),
            })
            .collect();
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
        let page = Page { title: self.vault.reveal(&written_title), blocks, sources };
        Outcome { reply: json!({ "ok": true }), page: Some(page) }
    }
}
