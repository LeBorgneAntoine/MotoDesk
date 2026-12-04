//! Protected mode: what is about a person stays on this PC.
//!
//! In everything the model reads, a name, a phone number, an e-mail, an address or a note is a
//! placeholder such as `[client 3]`. The same value keeps the same placeholder for the whole
//! conversation, so the model can still tell people apart and ask about one of them. What the
//! model writes back is turned into the real values before it reaches the screen.

use serde_json::{json, Value};
use sqlx::SqlitePool;

use super::catalog::{self, Kind, Personal};
use super::query::{Cell, Column, Op, QuerySpec, Table};
use crate::local_server::error::LocalResult;

/// A placeholder is short; a `[` followed by more than this is ordinary text.
const LONGEST: usize = 24;

fn category(what: Personal) -> &'static str {
    match what {
        Personal::Name => "client",
        Personal::Phone => "téléphone",
        Personal::Email => "e-mail",
        Personal::Address => "adresse",
        Personal::Note => "note",
        Personal::Plate => "plaque",
        Personal::Vin => "vin",
        Personal::Registration => "siren",
        Personal::Person => "personne",
        Personal::Supplier => "fournisseur",
        Personal::FileName => "fichier",
    }
}

#[derive(Debug, Clone)]
struct Entry {
    /// Without its brackets: `client 3`.
    token: String,
    category: String,
    /// A record's identifier, or the value itself.
    key: String,
    shown: String,
    new: bool,
}

/// The placeholders of one conversation.
#[derive(Debug, Clone, Default)]
pub struct Vault {
    entries: Vec<Entry>,
}

impl Vault {
    pub async fn load(db: &SqlitePool, conversation_id: &str) -> LocalResult<Self> {
        let rows: Vec<(String, String, String, String)> = sqlx::query_as(
            "SELECT token, category, ref_key, shown FROM assistant_tokens WHERE conversation_id = $1",
        )
        .bind(conversation_id)
        .fetch_all(db)
        .await?;
        let entries = rows
            .into_iter()
            .map(|(token, category, key, shown)| Entry { token, category, key, shown, new: false })
            .collect();
        Ok(Self { entries })
    }

    /// Keep the placeholders made since the last call.
    pub async fn save(&mut self, db: &SqlitePool, conversation_id: &str) -> LocalResult<()> {
        for entry in self.entries.iter_mut().filter(|entry| entry.new) {
            sqlx::query(
                "INSERT OR REPLACE INTO assistant_tokens (conversation_id, token, category, ref_key, shown)
                 VALUES ($1, $2, $3, $4, $5)",
            )
            .bind(conversation_id)
            .bind(&entry.token)
            .bind(&entry.category)
            .bind(&entry.key)
            .bind(&entry.shown)
            .execute(db)
            .await?;
            entry.new = false;
        }
        Ok(())
    }

    /// The placeholder standing for a value, brackets included.
    fn stand_in(&mut self, what: Personal, key: &str, shown: &str) -> String {
        let category = category(what);
        if let Some(entry) = self.entries.iter().find(|e| e.category == category && e.key == key) {
            return format!("[{}]", entry.token);
        }
        let number = self.entries.iter().filter(|e| e.category == category).count() + 1;
        let token = format!("{category} {number}");
        self.entries.push(Entry {
            token: token.clone(),
            category: category.to_string(),
            key: key.to_string(),
            shown: shown.to_string(),
            new: true,
        });
        format!("[{token}]")
    }

    fn find(&self, bracketed: &str) -> Option<&Entry> {
        let inner = bracketed.trim().strip_prefix('[')?.strip_suffix(']')?;
        let inner = inner.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
        self.entries.iter().find(|entry| entry.token == inner)
    }

    /// The client a placeholder stands for: its identifier and its name.
    pub fn client(&self, bracketed: &str) -> Option<(String, String)> {
        self.find(bracketed)
            .filter(|entry| entry.category == category(Personal::Name))
            .map(|entry| (entry.key.clone(), entry.shown.clone()))
    }

    /// The text with every known placeholder replaced by what it stands for.
    pub fn reveal(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(open) = rest.find('[') {
            out.push_str(&rest[..open]);
            rest = &rest[open..];
            let end = rest[1..].find(['[', ']']).map(|i| i + 1);
            match end.filter(|&end| rest.as_bytes()[end] == b']').and_then(|end| Some((end, self.find(&rest[..=end])?))) {
                Some((end, entry)) => {
                    out.push_str(&entry.shown);
                    rest = &rest[end + 1..];
                }
                None => {
                    out.push('[');
                    rest = &rest[1..];
                }
            }
        }
        out.push_str(rest);
        out
    }

    /// The same, in every string of a JSON value.
    pub fn reveal_value(&self, value: &mut Value) {
        match value {
            Value::String(text) => *text = self.reveal(text),
            Value::Array(items) => items.iter_mut().for_each(|item| self.reveal_value(item)),
            Value::Object(fields) => fields.values_mut().for_each(|item| self.reveal_value(item)),
            _ => {}
        }
    }

    /// The question as the database must be asked: placeholders the model repeats in a filter
    /// become the value, or for a record the identifier, they stand for.
    pub fn unmask(&self, spec: &QuerySpec) -> QuerySpec {
        let mut spec = spec.clone();
        let Some(dataset) = catalog::dataset(&spec.dataset) else { return spec };
        for filter in &mut spec.filters {
            let Some(field) = dataset.field(&filter.field) else { continue };
            // Only where a person's value belongs: nowhere else does a refusal quote it back.
            if field.personal.is_none() {
                continue;
            }
            let real = |value: &mut Value| -> bool {
                let Some(entry) = value.as_str().and_then(|text| self.find(text)) else { return false };
                *value = Value::String(if matches!(field.kind, Kind::Record(_)) { entry.key.clone() } else { entry.shown.clone() });
                true
            };
            match &mut filter.value {
                Value::Array(items) => items.iter_mut().for_each(|item| {
                    real(item);
                }),
                value => {
                    if real(value) && matches!(field.kind, Kind::Record(_)) && filter.op == Op::Contains {
                        filter.op = Op::Eq;
                    }
                }
            }
        }
        spec
    }

    /// One value as the model reads it.
    fn read_by_model(&mut self, cell: &Cell, column: &Column, protected: bool) -> Value {
        match (cell, column.personal) {
            (Cell::Empty, _) => Value::Null,
            (Cell::Number(number), _) if column.kind == "money" => json!(*number as f64 / 100.0),
            (Cell::Number(number), _) if column.kind == "quantity" => json!(*number as f64 / 1000.0),
            (Cell::Number(number), _) => json!(number),
            (Cell::Record { id, label }, Some(what)) if protected => json!(self.stand_in(what, id, label)),
            (Cell::Record { label, .. }, _) => json!(label),
            (Cell::Text(text), Some(what)) if protected => json!(self.stand_in(what, text, text)),
            (Cell::Text(text), _) => json!(text),
        }
    }

    /// An answer as the model reads it: how many rows, what adds up, and the first of them.
    pub fn summary_for_model(&mut self, table: &Table, protected: bool, shown: usize) -> Value {
        let columns: Vec<Value> = table
            .columns
            .iter()
            .map(|c| json!({ "name": c.name, "label": c.label, "kind": c.kind }))
            .collect();
        let totals: serde_json::Map<String, Value> = table
            .columns
            .iter()
            .zip(&table.totals)
            .filter_map(|(column, total)| {
                let total = (*total)?;
                let total = match column.kind.as_str() {
                    "money" => json!(total as f64 / 100.0),
                    "quantity" => json!(total as f64 / 1000.0),
                    _ => json!(total),
                };
                Some((column.name.clone(), total))
            })
            .collect();
        let rows: Vec<Value> = table
            .rows
            .iter()
            .take(shown)
            .map(|row| {
                Value::Array(
                    row.iter()
                        .zip(&table.columns)
                        .map(|(cell, column)| self.read_by_model(cell, column, protected))
                        .collect(),
                )
            })
            .collect();
        json!({
            "row_count": table.row_count,
            "columns": columns,
            "totals": totals,
            "first_rows": rows,
        })
    }
}

/// Reveals a text that arrives in pieces: a placeholder cut in two waits for its end.
#[derive(Debug, Default)]
pub struct Revealer {
    pending: String,
}

impl Revealer {
    pub fn push(&mut self, piece: &str, vault: &Vault) -> String {
        self.pending.push_str(piece);
        let keep = match self.pending.rfind('[') {
            Some(open) if !self.pending[open..].contains(']') && self.pending[open..].chars().count() <= LONGEST => open,
            _ => self.pending.len(),
        };
        let ready: String = self.pending.drain(..keep).collect();
        vault.reveal(&ready)
    }

    pub fn finish(&mut self, vault: &Vault) -> String {
        vault.reveal(&std::mem::take(&mut self.pending))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vault() -> Vault {
        let mut vault = Vault::default();
        assert_eq!(vault.stand_in(Personal::Name, "id-1", "Dupont Jean"), "[client 1]");
        assert_eq!(vault.stand_in(Personal::Name, "id-2", "Martin Léa"), "[client 2]");
        assert_eq!(vault.stand_in(Personal::Phone, "06 00 00 00 01", "06 00 00 00 01"), "[téléphone 1]");
        vault
    }

    #[test]
    fn a_value_keeps_its_placeholder() {
        let mut vault = vault();
        assert_eq!(vault.stand_in(Personal::Name, "id-1", "Dupont Jean"), "[client 1]");
        assert_eq!(vault.stand_in(Personal::Name, "id-3", "Dupont Jean"), "[client 3]", "a namesake is another person");
    }

    #[test]
    fn what_the_model_writes_shows_the_real_values() {
        let vault = vault();
        assert_eq!(
            vault.reveal("[client 2] ([Téléphone 1]) puis [client 9], [un lien](#/sales) et [[client 1]]"),
            "Martin Léa (06 00 00 00 01) puis [client 9], [un lien](#/sales) et [Dupont Jean]"
        );
    }

    #[test]
    fn a_placeholder_cut_between_two_pieces_waits_for_its_end() {
        let vault = vault();
        let text = "Merci [client 1], rappelez [téléphone 1] [";
        for size in [1, 3, 7] {
            let mut revealer = Revealer::default();
            let letters: Vec<char> = text.chars().collect();
            let mut out = String::new();
            for piece in letters.chunks(size) {
                let shown = revealer.push(&piece.iter().collect::<String>(), &vault);
                assert!(!shown.contains("[cli") && !shown.contains("[tél"), "pieces of {size}: {shown}");
                out.push_str(&shown);
            }
            out.push_str(&revealer.finish(&vault));
            assert_eq!(out, "Merci Dupont Jean, rappelez 06 00 00 00 01 [", "pieces of {size}");
        }
    }
}
