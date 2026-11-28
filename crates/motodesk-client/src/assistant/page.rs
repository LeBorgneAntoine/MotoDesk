//! A page of the canvas: what the assistant laid out, filled by the service from the shop's data.

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer};
use serde_json::Value;

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Page {
    #[serde(default)]
    pub title: String,
    #[serde(default, deserialize_with = "known_blocks")]
    pub blocks: Vec<Block>,
    #[serde(default)]
    pub sources: BTreeMap<String, Source>,
}

impl Page {
    /// The answer a table shows.
    pub fn table(&self, source: &str) -> Option<&Table> {
        self.sources.get(source).map(|source| &source.table)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Block {
    Heading {
        text: String,
    },
    Text {
        markdown: String,
    },
    Kpis {
        items: Vec<Kpi>,
    },
    Table {
        source: String,
        #[serde(default)]
        title: Option<String>,
        columns: Vec<String>,
    },
}

/// A block of a kind this interface does not know is left out, not the whole page.
fn known_blocks<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<Block>, D::Error> {
    let blocks = Vec::<Value>::deserialize(deserializer)?;
    Ok(blocks.into_iter().filter_map(|block| serde_json::from_value(block).ok()).collect())
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Kpi {
    pub label: String,
    /// `money` (cents) or `integer`.
    pub kind: String,
    pub value: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Source {
    pub table: Table,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Table {
    /// What was asked, in words written by the service from the question itself.
    #[serde(default)]
    pub description: String,
    pub columns: Vec<Column>,
    pub rows: Vec<Vec<Cell>>,
    /// How many rows answer the question, listed or not.
    pub row_count: i64,
    /// For each column that adds up, its sum over all those rows.
    #[serde(default)]
    pub totals: Vec<Option<i64>>,
}

impl Table {
    pub fn column(&self, name: &str) -> Option<usize> {
        self.columns.iter().position(|column| column.name == name)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Column {
    pub name: String,
    pub label: String,
    /// `text`, `money` (cents), `integer`, `date`, `flag`, `client`, `choice`.
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
pub enum Cell {
    Empty,
    Number(i64),
    Text(String),
    Client { id: String, label: String },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_reads_with_what_this_interface_knows() {
        let page: Page = serde_json::from_value(serde_json::json!({
            "title": "Payeurs",
            "blocks": [
                { "type": "heading", "text": "Octobre" },
                { "type": "chart", "source": "q1" },
                { "type": "kpis", "items": [{ "label": "Clients", "kind": "integer", "value": 2, "source": "q1", "stat": "rows", "column": null }] },
                { "type": "table", "source": "q1", "title": null, "columns": ["client", "total"] },
            ],
            "sources": { "q1": { "spec": { "dataset": "payments" }, "table": {
                "description": "Paiements",
                "columns": [{ "name": "client", "label": "Client", "kind": "client" }, { "name": "total", "label": "Total", "kind": "money" }],
                "rows": [[{ "id": "c1", "label": "Dupont Jean" }, 124000], [null, -5]],
                "row_count": 2,
                "totals": [null, 123995],
            } } },
        }))
        .unwrap();
        assert_eq!(page.blocks.len(), 3, "the chart is not known yet");
        let table = page.table("q1").unwrap();
        assert_eq!(table.column("total"), Some(1));
        assert_eq!(table.rows[0], [Cell::Client { id: "c1".into(), label: "Dupont Jean".into() }, Cell::Number(124_000)]);
        assert_eq!(table.rows[1], [Cell::Empty, Cell::Number(-5)]);
    }
}
