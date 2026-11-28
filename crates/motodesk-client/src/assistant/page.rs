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
    /// When its figures were last read again.
    #[serde(default)]
    pub refreshed_at: Option<String>,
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
    Callout {
        tone: Tone,
        text: String,
    },
    Divider,
    Chart {
        style: ChartStyle,
        source: String,
        #[serde(default)]
        title: Option<String>,
        /// The columns that name the points and give their values.
        label: String,
        value: String,
    },
    /// One row of an answer, field by field.
    Card {
        source: String,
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
    /// A file of the shared folder, or without one the shop's logo.
    Image {
        #[serde(default)]
        file: Option<String>,
        #[serde(default)]
        caption: Option<String>,
    },
    Question {
        question: String,
        choices: Vec<String>,
    },
    /// A change the assistant proposes: nothing is written until someone confirms it.
    Proposal {
        id: String,
        title: String,
        changes: Vec<Change>,
        status: Decision,
        #[serde(default)]
        error: Option<String>,
        /// What was made or changed, once applied.
        #[serde(default)]
        record: Option<Made>,
    },
    /// An invoice, a quote or a credit note, shown as it looks.
    Document {
        sale: String,
        name: String,
    },
    Columns {
        #[serde(deserialize_with = "known_columns")]
        columns: Vec<Vec<Block>>,
    },
}

/// One line of what a proposal would change.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Change {
    pub label: String,
    /// `None` for what does not exist yet.
    #[serde(default)]
    pub before: Option<String>,
    pub after: String,
}

/// Where a proposal stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Decision {
    Pending,
    Applied,
    Rejected,
    /// Confirmed, and refused by the application: `error` says why.
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Made {
    pub kind: String,
    pub id: String,
    pub label: String,
}

impl Page {
    /// The proposal a page asks to confirm and has not been answered.
    pub fn waiting(&self) -> bool {
        self.blocks.iter().any(|block| matches!(block, Block::Proposal { status: Decision::Pending, .. }))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    Info,
    Success,
    Warning,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChartStyle {
    Bar,
    Line,
    Donut,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Link {
    pub label: String,
    /// `#/screen` or an `https://` address.
    pub target: String,
}

fn known(blocks: Vec<Value>) -> Vec<Block> {
    blocks.into_iter().filter_map(|block| serde_json::from_value(block).ok()).collect()
}

fn known_columns<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<Vec<Block>>, D::Error> {
    Ok(Vec::<Vec<Value>>::deserialize(deserializer)?.into_iter().map(known).collect())
}

/// A block of a kind this interface does not know is left out, not the whole page.
fn known_blocks<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<Block>, D::Error> {
    Ok(known(Vec::<Value>::deserialize(deserializer)?))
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
    /// `text`, `money` (cents), `integer`, `number`, `year`, `quantity` (thousandths), `date`,
    /// `flag`, `choice`, or what a record points at: `client`, `vehicle`, `product`, `sale`,
    /// `order`, `supplier`, `file`.
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
pub enum Cell {
    Empty,
    Number(i64),
    Text(String),
    /// Something of the shop that can be opened: the column's kind says what.
    Record { id: String, label: String },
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
                { "type": "hologram", "source": "q1" },
                { "type": "columns", "columns": [[{ "type": "divider" }, { "type": "hologram" }], []] },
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
        assert_eq!(page.blocks.len(), 4, "a block of an unknown kind is left out");
        assert_eq!(page.blocks[1], Block::Columns { columns: vec![vec![Block::Divider], vec![]] });
        let table = page.table("q1").unwrap();
        assert_eq!(table.column("total"), Some(1));
        assert_eq!(table.rows[0], [Cell::Record { id: "c1".into(), label: "Dupont Jean".into() }, Cell::Number(124_000)]);
        assert_eq!(table.rows[1], [Cell::Empty, Cell::Number(-5)]);
    }
}
