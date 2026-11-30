//! A question about the shop's data, as the model asks it, answered from a read-only connection.
//!
//! The model names datasets and fields of [`super::catalog`] and gives values. Every piece of
//! SQL comes from the catalogue; every value is bound as a parameter. Nothing the model writes
//! becomes part of a statement.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::sqlite::{SqliteConnectOptions, SqliteRow};
use sqlx::{ConnectOptions as _, Row as _, SqliteConnection};

use super::catalog::{self, Dataset, Entity, Field, Kind, Personal};
use crate::local_server::routes::vehicle_categories::{self, Category};

pub const DEFAULT_LIMIT: u32 = 200;
pub const MAX_LIMIT: u32 = 1000;
const MAX_COLUMNS: usize = 16;
/// The most rows a file or a printed report holds.
pub const EXPORT_LIMIT: u32 = 20_000;
const TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuerySpec {
    pub dataset: String,
    #[serde(default, rename = "where", skip_serializing_if = "Vec::is_empty")]
    pub filters: Vec<Filter>,
    /// The columns of a plain list. Not used when `totals` or `group_by` are.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub columns: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub group_by: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub totals: Vec<Total>,
    /// Conditions on the totals.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub having: Vec<Filter>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sort: Vec<Sort>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Filter {
    /// A field of the dataset, or in `having` the name of a total.
    pub field: String,
    pub op: Op,
    #[serde(default)]
    pub value: Value,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Op {
    #[serde(alias = "=", alias = "==", alias = "equals")]
    Eq,
    #[serde(alias = "!=", alias = "<>")]
    Ne,
    #[serde(alias = ">")]
    Gt,
    #[serde(alias = ">=", alias = "gte")]
    Ge,
    #[serde(alias = "<")]
    Lt,
    #[serde(alias = "<=", alias = "lte")]
    Le,
    Between,
    #[serde(alias = "like")]
    Contains,
    In,
    #[serde(alias = "is_empty")]
    Empty,
    #[serde(alias = "is_not_empty")]
    NotEmpty,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Total {
    #[serde(rename = "fn")]
    pub function: Function,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    /// The column's name in the answer; one is given when none is asked.
    ///
    /// Never call a parameter of a tool by a reserved word of a programming language: this one
    /// was `as`, and a provider then rewrote the parameters' names (`dataset` came back as
    /// `datas1et`), so that no question could be asked at all. `as` is still read, for the
    /// pages kept before.
    #[serde(default, alias = "as")]
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Function {
    #[serde(alias = "COUNT")]
    Count,
    #[serde(alias = "SUM", alias = "total")]
    Sum,
    #[serde(alias = "avg", alias = "AVG", alias = "mean")]
    Average,
    #[serde(alias = "MIN")]
    Min,
    #[serde(alias = "MAX")]
    Max,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sort {
    pub by: String,
    #[serde(default)]
    pub desc: bool,
}

/// One column of an answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Column {
    pub name: String,
    pub label: String,
    /// `text`, `money` (cents), `integer`, `number`, `year`, `quantity` (thousandths), `date`,
    /// `flag`, `choice`, or what a record points at: `client`, `vehicle`, `product`, `sale`,
    /// `order`, `supplier`, `file`.
    pub kind: String,
    #[serde(skip)]
    pub personal: Option<Personal>,
}

/// One value of an answer. Serialized as `null`, a string, a number, or `{id, label}` for a
/// record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Cell {
    Empty,
    Number(i64),
    Text(String),
    Record { id: String, label: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Table {
    /// What was asked, in words written here and not by the model.
    pub description: String,
    pub columns: Vec<Column>,
    pub rows: Vec<Vec<Cell>>,
    /// How many rows answer the question, shown or not.
    pub row_count: i64,
    /// For each column that adds up, its sum over all those rows.
    pub totals: Vec<Option<i64>>,
}

/// Why a question has no answer. The text goes back to the model, which can ask again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused(pub String);

fn refused(reason: impl Into<String>) -> Refused {
    Refused(reason.into())
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Param {
    Text(String),
    Number(i64),
}

/// A column being selected: the SQL of its value and, for a record, of its name.
struct Selected {
    column: Column,
    value: String,
    shown: Option<String>,
    kind: Kind,
    /// Whether the sum of its values means something.
    adds_up: bool,
}

#[derive(Debug)]
struct Statement {
    /// The rows, each column under `c<i>` (and `n<i>` for a record's name).
    inner: String,
    params: Vec<Param>,
    order: String,
    limit: u32,
}

fn number(value: &Value, kind: Kind) -> Result<i64, Refused> {
    let amount = value.as_f64().ok_or_else(|| refused(format!("Valeur numérique attendue, reçu {value}.")))?;
    // The model gives euros and units; the database holds cents and thousandths.
    let scaled = match kind {
        Kind::Money | Kind::Price => amount * 100.0,
        Kind::Quantity => amount * 1000.0,
        _ => amount,
    };
    if !scaled.is_finite() || scaled.abs() > 1e15 {
        return Err(refused("Nombre hors limites."));
    }
    Ok(scaled.round() as i64)
}

fn date(value: &Value) -> Result<String, Refused> {
    let text = value.as_str().unwrap_or_default();
    NaiveDate::parse_from_str(text, "%Y-%m-%d")
        .map(|_| text.to_string())
        .map_err(|_| refused(format!("Date attendue au format AAAA-MM-JJ, reçu {value}.")))
}

fn param(value: &Value, kind: Kind, shop: &[Category]) -> Result<Param, Refused> {
    match kind {
        Kind::Money | Kind::Price | Kind::Integer | Kind::Number | Kind::Year | Kind::Quantity => number(value, kind).map(Param::Number),
        Kind::Flag => match value.as_bool() {
            Some(flag) => Ok(Param::Number(flag.into())),
            None => Err(refused("Valeur true ou false attendue.")),
        },
        Kind::Date => date(value).map(Param::Text),
        Kind::Choice(words) => {
            let word = value.as_str().unwrap_or_default();
            if words.iter().any(|(known, _)| *known == word) {
                Ok(Param::Text(word.to_string()))
            } else {
                let known: Vec<&str> = words.iter().map(|(known, _)| *known).collect();
                Err(refused(format!("Valeur inconnue {value} ; valeurs possibles : {}.", known.join(", "))))
            }
        }
        // By key or by name: the model reads both, the database holds the key.
        Kind::VehicleType => match vehicle_categories::find(shop, value.as_str().unwrap_or_default()) {
            Some(category) => Ok(Param::Text(category.key.clone())),
            None => Err(refused(format!("Valeur inconnue {value} ; valeurs possibles : {}.", catalog::vehicle_type_words(shop)))),
        },
        Kind::Text | Kind::Record(_) => value
            .as_str()
            .map(|text| Param::Text(text.to_string()))
            .ok_or_else(|| refused(format!("Texte attendu, reçu {value}."))),
    }
}

/// A pattern for each word searched: « Paul Essai » finds « Essai Paul ».
fn like(value: &Value) -> Result<Vec<Param>, Refused> {
    let text = value.as_str().ok_or_else(|| refused("`contains` attend un texte."))?;
    let escaped = |word: &str| word.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
    let words: Vec<Param> = text.split_whitespace().take(6).map(|word| Param::Text(format!("%{}%", escaped(word)))).collect();
    Ok(if words.is_empty() { vec![Param::Text("%".into())] } else { words })
}

/// The SQL of one condition on `sql` (the value) and `shown` (a record's name).
fn condition(
    sql: &str,
    shown: Option<&str>,
    kind: Kind,
    filter: &Filter,
    shop: &[Category],
    params: &mut Vec<Param>,
) -> Result<String, Refused> {
    let ordered = kind.is_ordered();
    let compare = |symbol: &str, params: &mut Vec<Param>| -> Result<String, Refused> {
        if !ordered {
            return Err(refused(format!("« {} » ne se compare pas avec cet opérateur.", filter.field)));
        }
        params.push(param(&filter.value, kind, shop)?);
        Ok(format!("{sql} {symbol} ?"))
    };
    Ok(match filter.op {
        Op::Eq | Op::Ne => {
            let wanted = param(&filter.value, kind, shop)?;
            // A record is named by its identifier or by what it is shown by.
            if let (Kind::Record(_), Some(shown)) = (kind, shown) {
                params.push(wanted.clone());
                params.push(wanted);
                let both = format!("({sql} IS ? OR {shown} IS ?)");
                if filter.op == Op::Eq { both } else { format!("NOT {both}") }
            } else {
                params.push(wanted);
                format!("{sql} {} ?", if filter.op == Op::Eq { "IS" } else { "IS NOT" })
            }
        }
        Op::Gt => compare(">", params)?,
        Op::Ge => compare(">=", params)?,
        Op::Lt => compare("<", params)?,
        Op::Le => compare("<=", params)?,
        Op::Between => {
            let bounds = filter.value.as_array().filter(|bounds| bounds.len() == 2);
            let bounds = bounds.ok_or_else(|| refused("`between` attend [début, fin]."))?;
            if !ordered {
                return Err(refused(format!("« {} » n'a pas d'intervalle.", filter.field)));
            }
            params.push(param(&bounds[0], kind, shop)?);
            params.push(param(&bounds[1], kind, shop)?);
            format!("{sql} BETWEEN ? AND ?")
        }
        Op::Contains => {
            let target = match kind {
                Kind::Text => sql,
                Kind::Record(_) => shown.unwrap_or(sql),
                _ => return Err(refused(format!("`contains` ne s'applique pas à « {} ».", filter.field))),
            };
            let words = like(&filter.value)?;
            let all = vec![format!("{target} LIKE ? ESCAPE '\\'"); words.len()].join(" AND ");
            params.extend(words);
            format!("({all})")
        }
        Op::In => {
            let values = filter.value.as_array().filter(|values| !values.is_empty() && values.len() <= 500);
            let values = values.ok_or_else(|| refused("`in` attend une liste de 1 à 500 valeurs."))?;
            let marks = vec!["?"; values.len()].join(", ");
            let wanted = values.iter().map(|value| param(value, kind, shop)).collect::<Result<Vec<_>, _>>()?;
            if let (Kind::Record(_), Some(shown)) = (kind, shown) {
                params.extend(wanted.iter().cloned());
                params.extend(wanted);
                format!("({sql} IN ({marks}) OR {shown} IN ({marks}))")
            } else {
                params.extend(wanted);
                format!("{sql} IN ({marks})")
            }
        }
        Op::Empty => format!("COALESCE({sql}, '') = ''"),
        Op::NotEmpty => format!("COALESCE({sql}, '') <> ''"),
    })
}

fn known(dataset: &Dataset, name: &str) -> Result<&'static Field, Refused> {
    dataset.field(name).ok_or_else(|| {
        let fields: Vec<&str> = dataset.fields.iter().map(|field| field.name).collect();
        refused(format!("Champ inconnu « {name} » dans {} ; champs : {}.", dataset.name, fields.join(", ")))
    })
}

fn plain(field: &Field) -> Selected {
    Selected {
        column: Column {
            name: field.name.to_string(),
            label: field.label.to_string(),
            kind: field.kind.name().to_string(),
            personal: field.personal,
        },
        value: field.sql.to_string(),
        shown: field.shown.map(str::to_string),
        kind: field.kind,
        adds_up: field.kind.adds_up(),
    }
}

/// A field to group by. A date can be taken by month or by year: `date:month`, `date:year`.
fn group_key(dataset: &Dataset, name: &str) -> Result<Selected, Refused> {
    let Some((name, period)) = name.split_once(':') else {
        return Ok(Selected { adds_up: false, ..plain(known(dataset, name)?) });
    };
    let field = known(dataset, name)?;
    let (length, word) = match period {
        "month" => (7, "Mois"),
        "year" => (4, "Année"),
        _ => return Err(refused("Une date se regroupe par `:month` ou `:year`.")),
    };
    if field.kind != Kind::Date {
        return Err(refused(format!("« {name} » n'est pas une date.")));
    }
    let mut key = plain(field);
    key.column.name = format!("{name}_{period}");
    key.column.label = word.to_string();
    key.column.kind = Kind::Text.name().to_string();
    key.kind = Kind::Text;
    key.value = format!("substr({}, 1, {length})", field.sql);
    Ok(key)
}

fn total(dataset: &Dataset, total: &Total) -> Result<Selected, Refused> {
    let name_ok = !total.name.is_empty()
        && total.name.len() <= 40
        && total.name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !name_ok {
        return Err(refused("Le nom d'un total (`name`) s'écrit en lettres, chiffres et `_`."));
    }
    let field = total.field.as_deref().map(|name| known(dataset, name)).transpose()?;
    let adds_up = matches!(total.function, Function::Sum) || (total.function == Function::Count && field.is_none());
    let (sql, kind, label) = match (total.function, field) {
        (Function::Count, None) => ("COUNT(*)".to_string(), Kind::Integer, "Nombre".to_string()),
        (Function::Count, Some(field)) => (format!("COUNT(DISTINCT {})", field.sql), Kind::Integer, format!("Nombre ({})", field.label)),
        (_, None) => return Err(refused("Ce total a besoin d'un champ (`field`).")),
        (function, Some(field)) => {
            let ordered = field.kind.is_ordered();
            let (sql, word) = match function {
                Function::Sum if field.kind.adds_up() => (format!("COALESCE(SUM({}), 0)", field.sql), "Total"),
                Function::Average if field.kind.adds_up() => (format!("CAST(ROUND(AVG({})) AS INTEGER)", field.sql), "Moyenne"),
                Function::Min if ordered => (format!("MIN({})", field.sql), "Minimum"),
                Function::Max if ordered => (format!("MAX({})", field.sql), "Maximum"),
                _ => return Err(refused(format!("Ce calcul ne s'applique pas à « {} ».", field.name))),
            };
            (sql, field.kind, format!("{word} ({})", field.label))
        }
    };
    Ok(Selected {
        column: Column { name: total.name.clone(), label, kind: kind.name().to_string(), personal: None },
        value: sql,
        shown: None,
        kind,
        adds_up,
    })
}

/// The question as it will be run: every total named, and a count of « everything » counting rows.
pub fn completed(spec: &QuerySpec) -> QuerySpec {
    let mut spec = spec.clone();
    let mut taken: Vec<String> = spec.totals.iter().map(|total| total.name.clone()).collect();
    for total in &mut spec.totals {
        if total.function == Function::Count && matches!(total.field.as_deref(), Some("" | "*" | "id")) {
            total.field = None;
        }
        if total.name.is_empty() {
            let base = match total.function {
                Function::Count => "nombre",
                Function::Sum => "total",
                Function::Average => "moyenne",
                Function::Min => "minimum",
                Function::Max => "maximum",
            };
            let mut name = base.to_string();
            let mut i = 2;
            while taken.contains(&name) {
                name = format!("{base}_{i}");
                i += 1;
            }
            taken.push(name.clone());
            total.name = name;
        }
    }
    spec
}

fn build(spec: &QuerySpec, shop: &[Category]) -> Result<(Statement, Vec<Selected>, &'static Dataset), Refused> {
    let dataset = catalog::dataset(&spec.dataset).ok_or_else(|| {
        let names: Vec<&str> = catalog::DATASETS.iter().map(|dataset| dataset.name).collect();
        refused(format!("Jeu de données inconnu « {} » ; disponibles : {}.", spec.dataset, names.join(", ")))
    })?;
    let grouped = !spec.group_by.is_empty() || !spec.totals.is_empty();

    let mut selected = Vec::new();
    if grouped {
        for name in &spec.group_by {
            selected.push(group_key(dataset, name)?);
        }
        for wanted in &spec.totals {
            selected.push(total(dataset, wanted)?);
        }
    } else if spec.columns.is_empty() {
        for name in dataset.default_columns {
            selected.push(plain(known(dataset, name)?));
        }
    } else {
        for name in &spec.columns {
            selected.push(plain(known(dataset, name)?));
        }
    }
    let mut names: Vec<&str> = selected.iter().map(|s| s.column.name.as_str()).collect();
    names.sort_unstable();
    if names.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(refused("Deux colonnes portent le même nom."));
    }
    if selected.is_empty() || selected.len() > MAX_COLUMNS {
        return Err(refused(format!("Demandez entre 1 et {MAX_COLUMNS} colonnes.")));
    }

    let mut params = Vec::new();
    let list: Vec<String> = selected
        .iter()
        .enumerate()
        .map(|(i, column)| match (&column.shown, grouped) {
            (Some(shown), true) => format!("{} AS c{i}, MAX({shown}) AS n{i}", column.value),
            (Some(shown), false) => format!("{} AS c{i}, {shown} AS n{i}", column.value),
            (None, _) => format!("{} AS c{i}", column.value),
        })
        .collect();

    let mut conditions = vec![dataset.base.to_string()];
    if spec.filters.len() > 20 || spec.having.len() > 10 {
        return Err(refused("Trop de conditions."));
    }
    for filter in &spec.filters {
        let field = known(dataset, &filter.field)?;
        conditions.push(condition(field.sql, field.shown, field.kind, filter, shop, &mut params)?);
    }
    let mut inner = format!("SELECT {} FROM {} WHERE {}", list.join(", "), dataset.from, conditions.join(" AND "));

    if !spec.group_by.is_empty() {
        let keys: Vec<&str> = selected[..spec.group_by.len()].iter().map(|s| s.value.as_str()).collect();
        inner.push_str(&format!(" GROUP BY {}", keys.join(", ")));
    }
    if !spec.having.is_empty() {
        if !grouped || spec.group_by.is_empty() {
            return Err(refused("`having` demande un `group_by`."));
        }
        let mut having = Vec::new();
        for filter in &spec.having {
            let target = selected[spec.group_by.len()..]
                .iter()
                .find(|s| s.column.name == filter.field)
                .ok_or_else(|| refused(format!("`having` porte sur un total : « {} » n'en est pas un.", filter.field)))?;
            having.push(condition(&target.value, None, target.kind, filter, shop, &mut params)?);
        }
        inner.push_str(&format!(" HAVING {}", having.join(" AND ")));
    }

    let mut order = Vec::new();
    for sort in &spec.sort {
        let i = selected
            .iter()
            .position(|s| s.column.name == sort.by)
            .ok_or_else(|| refused(format!("Tri sur « {} », qui n'est pas une colonne du résultat.", sort.by)))?;
        let column = if selected[i].shown.is_some() { format!("n{i}") } else { format!("c{i}") };
        order.push(format!("{column} {}", if sort.desc { "DESC" } else { "ASC" }));
    }
    // A stable order: the same question gives the same list.
    order.extend((0..selected.len()).map(|i| if selected[i].shown.is_some() { format!("n{i}") } else { format!("c{i}") }));
    if spec.sort.is_empty() && !grouped {
        // The dataset's own order, which names columns of the tables and so goes inside.
        inner.push_str(&format!(" ORDER BY {}", dataset.order));
        order.clear();
    }

    let limit = spec.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    Ok((Statement { inner, params, order: order.join(", "), limit }, selected, dataset))
}

async fn fetch(connection: &mut SqliteConnection, sql: &str, params: &[Param]) -> Result<Vec<SqliteRow>, sqlx::Error> {
    let mut query = sqlx::query(sql);
    for param in params {
        query = match param {
            Param::Text(text) => query.bind(text.clone()),
            Param::Number(number) => query.bind(*number),
        };
    }
    query.fetch_all(connection).await
}

fn cell(row: &SqliteRow, i: usize, column: &Selected) -> Result<Cell, sqlx::Error> {
    let name = format!("c{i}");
    Ok(match column.kind {
        Kind::Money | Kind::Price | Kind::Integer | Kind::Number | Kind::Year | Kind::Quantity | Kind::Flag => {
            row.try_get::<Option<i64>, _>(name.as_str())?.map_or(Cell::Empty, Cell::Number)
        }
        Kind::Record(_) => {
            let id: Option<String> = row.try_get(name.as_str())?;
            let label: Option<String> = row.try_get(format!("n{i}").as_str())?;
            match id {
                Some(id) => Cell::Record { id, label: label.unwrap_or_default() },
                None => Cell::Empty,
            }
        }
        Kind::Text | Kind::Date | Kind::Choice(_) | Kind::VehicleType => row
            .try_get::<Option<String>, _>(name.as_str())?
            .filter(|text| !text.is_empty())
            .map_or(Cell::Empty, Cell::Text),
    })
}

async fn read(connection: &mut SqliteConnection, statement: &Statement, selected: &[Selected]) -> Result<(Vec<Vec<Cell>>, i64, Vec<Option<i64>>), sqlx::Error> {
    let adding: Vec<usize> = (0..selected.len()).filter(|i| selected[*i].adds_up).collect();
    let mut summary = vec!["COUNT(*) AS matched".to_string()];
    summary.extend(adding.iter().map(|i| format!("SUM(c{i}) AS s{i}")));
    let counted = format!("SELECT {} FROM ({})", summary.join(", "), statement.inner);
    let counts = fetch(connection, &counted, &statement.params).await?;
    let counts = counts.first().ok_or(sqlx::Error::RowNotFound)?;
    let row_count: i64 = counts.try_get("matched")?;
    let mut totals = vec![None; selected.len()];
    for i in adding {
        totals[i] = counts.try_get::<Option<i64>, _>(format!("s{i}").as_str())?;
    }

    let sql = if statement.order.is_empty() {
        format!("{} LIMIT {}", statement.inner, statement.limit)
    } else {
        format!("SELECT * FROM ({}) ORDER BY {} LIMIT {}", statement.inner, statement.order, statement.limit)
    };
    let rows = fetch(connection, &sql, &statement.params).await?;
    let rows = rows
        .iter()
        .map(|row| selected.iter().enumerate().map(|(i, column)| cell(row, i, column)).collect::<Result<Vec<_>, _>>())
        .collect::<Result<Vec<_>, _>>()?;
    Ok((rows, row_count, totals))
}

/// Answer a question from the database of `data_dir`, on a connection that cannot write.
pub async fn run(data_dir: &Path, spec: &QuerySpec) -> Result<Table, Refused> {
    let spec = &completed(spec);
    let (mut connection, shop) = open(data_dir).await?;
    let (statement, selected, dataset) = build(spec, &shop)?;
    answer(&mut connection, spec, statement, selected, dataset, &shop).await
}

/// The same question with every row it has, up to [`EXPORT_LIMIT`]: for a file or a sheet of
/// paper. A question that asked for its first rows only (`limit`) still gets those.
pub async fn run_whole(data_dir: &Path, spec: &QuerySpec) -> Result<Table, Refused> {
    let spec = &completed(spec);
    let (mut connection, shop) = open(data_dir).await?;
    let (mut statement, selected, dataset) = build(spec, &shop)?;
    if spec.limit.is_none() {
        statement.limit = EXPORT_LIMIT;
    }
    answer(&mut connection, spec, statement, selected, dataset, &shop).await
}

/// A connection that cannot write, and the shop's vehicle categories as it holds them now.
async fn open(data_dir: &Path) -> Result<(SqliteConnection, Vec<Category>), Refused> {
    let unreadable = |error: String| {
        tracing::warn!(%error, "the assistant's query could not open the database");
        refused("La base n'a pas pu répondre à cette question.")
    };
    let options = SqliteConnectOptions::new()
        .filename(data_dir.join("local.db"))
        .read_only(true)
        .busy_timeout(Duration::from_secs(5))
        .disable_statement_logging();
    let mut connection = options.connect().await.map_err(|e| unreadable(e.to_string()))?;
    let shop = vehicle_categories::load(&mut connection).await.map_err(|e| unreadable(e.to_string()))?;
    Ok((connection, shop))
}

async fn answer(
    connection: &mut SqliteConnection,
    spec: &QuerySpec,
    statement: Statement,
    selected: Vec<Selected>,
    dataset: &'static Dataset,
    shop: &[Category],
) -> Result<Table, Refused> {
    let unreadable = |error: String| {
        tracing::warn!(%error, dataset = dataset.name, "the assistant's query failed");
        refused("La base n'a pas pu répondre à cette question.")
    };
    let answer = tokio::time::timeout(TIMEOUT, read(connection, &statement, &selected)).await;
    let (rows, row_count, totals) = match answer {
        Ok(answer) => answer.map_err(|e| unreadable(e.to_string()))?,
        Err(_) => return Err(refused("La question est trop longue à calculer : resserrez la période.")),
    };

    // Words for the codes the database holds.
    let rows = rows
        .into_iter()
        .map(|row| {
            row.into_iter()
                .zip(&selected)
                .map(|(cell, column)| match (cell, column.kind) {
                    (Cell::Text(code), Kind::Choice(words)) => {
                        Cell::Text(words.iter().find(|(word, _)| *word == code).map_or(code, |(_, shown)| shown.to_string()))
                    }
                    (Cell::Text(code), Kind::VehicleType) => {
                        let label = shop.iter().find(|category| category.key == code).map(|category| category.label.clone());
                        Cell::Text(label.unwrap_or(code))
                    }
                    (cell, _) => cell,
                })
                .collect()
        })
        .collect();

    Ok(Table {
        description: describe(dataset, spec, shop),
        columns: selected.into_iter().map(|s| s.column).collect(),
        rows,
        row_count,
        totals,
    })
}

// ---- in words ----------------------------------------------------------------------------------

/// `1234567` cents as « 12 345,67 € ».
pub fn euros(cents: i64) -> String {
    let sign = if cents < 0 { "-" } else { "" };
    let cents = cents.unsigned_abs();
    let digits = (cents / 100).to_string();
    let mut grouped = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            grouped.push('\u{202f}');
        }
        grouped.push(digit);
    }
    format!("{sign}{grouped},{:02} €", cents % 100)
}

fn written(value: &Value, kind: Kind, shop: &[Category]) -> String {
    match (kind, value) {
        (Kind::VehicleType, Value::String(word)) => {
            vehicle_categories::find(shop, word).map_or(word.clone(), |category| category.label.clone())
        }
        (Kind::Money | Kind::Price, value) => number(value, kind).map(euros).unwrap_or_else(|_| value.to_string()),
        (Kind::Date, Value::String(text)) => NaiveDate::parse_from_str(text, "%Y-%m-%d")
            .map(|day| day.format("%d/%m/%Y").to_string())
            .unwrap_or_else(|_| text.clone()),
        (Kind::Choice(words), Value::String(word)) => {
            words.iter().find(|(known, _)| known == word).map_or(word.clone(), |(_, shown)| shown.to_string())
        }
        (_, Value::String(text)) => format!("« {text} »"),
        (_, Value::Bool(flag)) => if *flag { "oui".into() } else { "non".into() },
        (_, Value::Array(values)) => values.iter().map(|value| written(value, kind, shop)).collect::<Vec<_>>().join(", "),
        (_, value) => value.to_string(),
    }
}

fn phrase(label: &str, kind: Kind, filter: &Filter, shop: &[Category]) -> String {
    // A record chosen by its identifier: that means nothing to a reader.
    if matches!(kind, Kind::Record(_)) && matches!(filter.op, Op::Eq | Op::In | Op::Ne) {
        let values: Vec<&Value> = filter.value.as_array().map_or_else(|| vec![&filter.value], |all| all.iter().collect());
        let is_id = |value: &&Value| value.as_str().is_some_and(|text| text.len() >= 32 && text.matches('-').count() == 4);
        if kind == Kind::Record(Entity::Client) || values.iter().any(is_id) {
            let chosen = if values.len() == 1 { "un choix précis".to_string() } else { format!("{} choisis", values.len()) };
            return match filter.op {
                Op::Ne => format!("{label} : sauf {chosen}"),
                _ => format!("{label} : {chosen}"),
            };
        }
    }
    let value = || written(&filter.value, kind, shop);
    let pair = |i: usize| written(filter.value.get(i).unwrap_or(&Value::Null), kind, shop);
    match filter.op {
        Op::Eq => format!("{label} : {}", value()),
        Op::Ne => format!("{label} différent de {}", value()),
        Op::Gt if kind == Kind::Date => format!("{label} après le {}", value()),
        Op::Lt if kind == Kind::Date => format!("{label} avant le {}", value()),
        Op::Ge if kind == Kind::Date => format!("{label} depuis le {}", value()),
        Op::Le if kind == Kind::Date => format!("{label} jusqu'au {}", value()),
        Op::Gt => format!("{label} > {}", value()),
        Op::Ge => format!("{label} ≥ {}", value()),
        Op::Lt => format!("{label} < {}", value()),
        Op::Le => format!("{label} ≤ {}", value()),
        Op::Between if kind == Kind::Date => format!("{label} du {} au {}", pair(0), pair(1)),
        Op::Between => format!("{label} entre {} et {}", pair(0), pair(1)),
        Op::Contains => format!("{label} contient {}", value()),
        Op::In => format!("{label} parmi {}", value()),
        Op::Empty => format!("{label} non renseigné"),
        Op::NotEmpty => format!("{label} renseigné"),
    }
}

/// « Paiements · Date du 01/10/2026 au 31/10/2026 · par Client · Total (Montant) > 300,00 € ».
fn describe(dataset: &Dataset, spec: &QuerySpec, shop: &[Category]) -> String {
    let mut parts = vec![dataset.label.to_string()];
    for filter in &spec.filters {
        if let Some(field) = dataset.field(&filter.field) {
            parts.push(phrase(field.label, field.kind, filter, shop));
        }
    }
    if !spec.group_by.is_empty() {
        let labels: Vec<String> = spec.group_by.iter().filter_map(|name| group_key(dataset, name).ok()).map(|key| key.column.label).collect();
        parts.push(format!("par {}", labels.join(", ")));
    }
    let totals: BTreeMap<&str, Selected> =
        spec.totals.iter().filter_map(|wanted| total(dataset, wanted).ok().map(|s| (wanted.name.as_str(), s))).collect();
    for filter in &spec.having {
        if let Some(total) = totals.get(filter.field.as_str()) {
            parts.push(phrase(&total.column.label, total.kind, filter, shop));
        }
    }
    parts.join(" · ")
}

#[cfg(test)]
mod tests;
