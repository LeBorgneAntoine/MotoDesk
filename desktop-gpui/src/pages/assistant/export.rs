//! A page of the canvas as a file: the blocks of a report for the PDF, the rows of a table for a
//! spreadsheet. Values are written as the screen writes them.

use std::collections::BTreeMap;

use motodesk_client::assistant::page::{Block, Cell, Column, Page, Table};
use motodesk_client::assistant::report::{self, Report};
use motodesk_client::assistant::{self, SheetValue};
use motodesk_client::templates::render::{Picture, Pictures};
use motodesk_client::templates::sample::shop_block;
use motodesk_client::{Client, company, settings};

use super::canvas::{footnote, points, written};
use crate::format::{date, euros, integer, number};

/// A picture of a report is named by its file, "" being the logo.
const PICTURE_HEIGHT: f64 = 60.0;

fn print_column(column: &Column) -> report::Column {
    let (right, width) = match column.kind.as_str() {
        "money" => (true, Some(28.0)),
        "integer" | "number" | "quantity" | "year" => (true, Some(20.0)),
        "date" => (false, Some(22.0)),
        "flag" => (false, Some(16.0)),
        _ if column.name.ends_with("phone") => (false, Some(28.0)),
        _ => (false, None),
    };
    report::Column { label: column.label.clone(), right, width }
}

fn shown(table: &Table, names: &[String]) -> Vec<usize> {
    names.iter().filter_map(|name| table.column(name)).collect()
}

fn cell(table: &Table, row: &[Cell], at: usize) -> String {
    written(row.get(at).unwrap_or(&Cell::Empty), &table.columns[at])
}

fn figure(kind: &str, value: i64) -> String {
    match kind {
        "money" => euros(value),
        "quantity" => number(value as f64 / 1000.0),
        _ => integer(value),
    }
}

struct Writer<'a> {
    tables: &'a BTreeMap<String, Table>,
    blocks: Vec<report::Block>,
}

impl Writer<'_> {
    fn heading(&mut self, title: &Option<String>) {
        if let Some(title) = title {
            self.blocks.push(report::Block::Heading(title.clone()));
        }
    }

    fn block(&mut self, block: &Block) {
        let tables = self.tables;
        match block {
            Block::Heading { text } => self.blocks.push(report::Block::Heading(text.clone())),
            Block::Text { markdown } => self.blocks.extend(report::from_markdown(markdown)),
            Block::Callout { text, .. } => self.blocks.push(report::Block::Paragraph(text.clone())),
            Block::Divider => self.blocks.push(report::Block::Rule),
            Block::Kpis { items } => {
                let items = items.iter().map(|item| (item.label.clone(), figure(&item.kind, item.value))).collect();
                self.blocks.push(report::Block::Figures(items));
            }
            Block::Table { source, title, columns } => {
                let Some(table) = tables.get(source) else { return };
                let at = shown(table, columns);
                self.heading(title);
                self.blocks.push(report::Block::Note(table.description.clone()));
                self.blocks.push(report::Block::Table {
                    columns: at.iter().map(|&i| print_column(&table.columns[i])).collect(),
                    rows: table.rows.iter().map(|row| at.iter().map(|&i| cell(table, row, i)).collect()).collect(),
                });
                self.blocks.push(report::Block::Note(footnote(table, &at)));
            }
            Block::Chart { source, title, label, value, .. } => {
                let Some(table) = tables.get(source) else { return };
                self.heading(title);
                self.blocks.push(report::Block::Note(table.description.clone()));
                let bars = points(table, label, value).into_iter().map(|p| (p.label.to_string(), p.value, p.shown.to_string())).collect();
                self.blocks.push(report::Block::Bars(bars));
            }
            Block::Card { source, row, title } => {
                let Some((table, cells)) = tables.get(source).and_then(|t| t.rows.get(*row).map(|cells| (t, cells))) else { return };
                self.heading(title);
                let lines: Vec<String> = (0..table.columns.len()).map(|i| format!("{} : {}", table.columns[i].label, cell(table, cells, i))).collect();
                self.blocks.push(report::Block::Paragraph(lines.join("\n")));
            }
            Block::Timeline { source, title, date: day, label, detail } => {
                let Some(table) = tables.get(source) else { return };
                self.heading(title);
                let at: Vec<usize> = [Some(day), Some(label), detail.as_ref()].into_iter().flatten().filter_map(|name| table.column(name)).collect();
                let lines: Vec<String> =
                    table.rows.iter().map(|row| at.iter().map(|&i| cell(table, row, i)).collect::<Vec<_>>().join(" · ")).collect();
                self.blocks.push(report::Block::Paragraph(lines.join("\n")));
            }
            // A screen of the app means nothing on paper.
            Block::Links { items } => {
                let lines: Vec<String> =
                    items.iter().filter(|l| !l.target.starts_with("#/")).map(|l| format!("{} : {}", l.label, l.target)).collect();
                if !lines.is_empty() {
                    self.blocks.push(report::Block::Paragraph(lines.join("\n")));
                }
            }
            Block::Image { file, caption } => {
                self.blocks.push(report::Block::Picture { source: file.clone().unwrap_or_default(), height: PICTURE_HEIGHT });
                if let Some(caption) = caption {
                    self.blocks.push(report::Block::Note(caption.clone()));
                }
            }
            // A change waiting for a click is not part of a report.
            Block::Question { .. } | Block::Proposal { .. } => {}
            Block::Document { name, .. } => {
                self.blocks.push(report::Block::Note(format!("Document {name} : à imprimer depuis l'écran Ventes.")));
            }
            Block::Columns { columns } => columns.iter().flatten().for_each(|block| self.block(block)),
        }
    }
}

/// The blocks of the report of a page, its tables as given (every row, not only those listed).
pub fn blocks(page: &Page, tables: &BTreeMap<String, Table>) -> Vec<report::Block> {
    let mut writer = Writer { tables, blocks: Vec::new() };
    page.blocks.iter().for_each(|block| writer.block(block));
    writer.blocks
}

/// Every row of a page's answers: those listed, or all of them where there are more.
async fn whole(client: &Client, artifact_id: &str, page: &Page) -> Result<BTreeMap<String, Table>, motodesk_client::ApiError> {
    let mut tables = BTreeMap::new();
    for (name, source) in &page.sources {
        let table = &source.table;
        let table = if table.row_count > table.rows.len() as i64 {
            assistant::all_rows(client, artifact_id, name).await?
        } else {
            table.clone()
        };
        tables.insert(name.clone(), table);
    }
    Ok(tables)
}

/// The line under a report's title.
async fn subtitle(client: &Client) -> String {
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    let edited = format!("Édité le {}", date(&today));
    // The shop as its documents name it.
    let company = company::get(client).await.ok();
    let known = settings::list(client).await.unwrap_or_default();
    let shop = shop_block(company.as_ref(), &known);
    match shop.get("name").and_then(|name| name.as_str()).filter(|name| !name.trim().is_empty()) {
        Some(name) => format!("{name} · {edited}"),
        None => edited,
    }
}

/// The PDF of a page.
pub async fn page_pdf(client: &Client, artifact_id: &str, title: &str, page: &Page) -> Result<Vec<u8>, motodesk_client::ApiError> {
    let tables = whole(client, artifact_id, page).await?;
    let blocks = blocks(page, &tables);
    let mut pictures = Pictures::new();
    for block in &blocks {
        if let report::Block::Picture { source, .. } = block
            && let Some(picture) = assistant::picture(client, source).await.ok().flatten().and_then(|bytes| Picture::decode(&bytes))
        {
            pictures.insert(source.clone(), picture);
        }
    }
    Ok(report::pdf(&Report { title: title.to_string(), subtitle: subtitle(client).await, blocks, pictures }))
}

/// The PDF of a text written in markdown.
pub async fn text_pdf(client: &Client, title: &str, markdown: &str) -> Vec<u8> {
    report::pdf(&Report { title: title.to_string(), subtitle: subtitle(client).await, blocks: report::from_markdown(markdown), pictures: Pictures::new() })
}

/// A value as a spreadsheet reads it: numbers without spaces or sign of money.
pub fn sheet_value(value: &Cell, column: &Column) -> SheetValue {
    let decimals = |value: i64, places: usize| {
        let scale = 10_i64.pow(places as u32);
        let sign = if value < 0 { "-" } else { "" };
        let value = value.abs();
        SheetValue::Number(format!("{sign}{},{:0places$}", value / scale, value % scale))
    };
    match (value, column.kind.as_str()) {
        (Cell::Number(n), "money") => decimals(*n, 2),
        (Cell::Number(n), "quantity") => decimals(*n, 3),
        (Cell::Number(n), "integer" | "number" | "year") => SheetValue::Number(n.to_string()),
        (Cell::Empty, _) => SheetValue::Text(String::new()),
        (value, _) => SheetValue::Text(written(value, column)),
    }
}

/// The spreadsheet of some columns of a table.
pub fn sheet(table: &Table, columns: &[String]) -> Vec<u8> {
    let at = shown(table, columns);
    let headers: Vec<String> = at.iter().map(|&i| table.columns[i].label.clone()).collect();
    let rows: Vec<Vec<SheetValue>> = table
        .rows
        .iter()
        .map(|row| at.iter().map(|&i| sheet_value(row.get(i).unwrap_or(&Cell::Empty), &table.columns[i])).collect())
        .collect();
    assistant::spreadsheet(&headers, &rows)
}

#[cfg(test)]
mod tests {
    // Not `super::*`: it would bring in GPUI's own `test` attribute in place of Rust's.
    use std::collections::BTreeMap;

    use motodesk_client::assistant::page::{Block, Cell, Column, Page, Table};
    use motodesk_client::assistant::report;

    use super::{blocks, sheet};

    fn table() -> Table {
        let column = |name: &str, kind: &str| Column { name: name.into(), label: name.to_uppercase(), kind: kind.into() };
        Table {
            description: "Paiements".into(),
            columns: vec![column("client", "client"), column("total", "money"), column("stock", "quantity")],
            rows: vec![
                vec![Cell::Record { id: "c".into(), label: "=Dupont".into() }, Cell::Number(-123_405), Cell::Number(1500)],
                vec![Cell::Empty, Cell::Number(5), Cell::Empty],
            ],
            row_count: 2,
            totals: vec![None, Some(-123_400), None],
        }
    }

    #[test]
    fn a_spreadsheet_holds_numbers_it_can_add_up() {
        let file = sheet(&table(), &["client".into(), "total".into(), "stock".into()]);
        assert_eq!(String::from_utf8(file[3..].to_vec()).unwrap(), "CLIENT;TOTAL;STOCK\r\n'=Dupont;-1234,05;1,500\r\n;0,05;");
    }

    #[test]
    fn a_page_is_written_block_after_block() {
        let page = Page {
            blocks: vec![
                Block::Columns { columns: vec![vec![Block::Divider], vec![Block::Text { markdown: "## Titre".into() }]] },
                Block::Table { source: "q1".into(), title: Some("Payeurs".into()), columns: vec!["client".into()] },
                Block::Table { source: "q9".into(), title: None, columns: vec![] },
                Block::Question { question: "?".into(), choices: vec![] },
            ],
            ..Default::default()
        };
        let written = blocks(&page, &BTreeMap::from([("q1".to_string(), table())]));
        let kinds: Vec<&str> = written
            .iter()
            .map(|block| match block {
                report::Block::Heading(_) => "heading",
                report::Block::Note(_) => "note",
                report::Block::Table { .. } => "table",
                report::Block::Rule => "rule",
                _ => "other",
            })
            .collect();
        assert_eq!(kinds, ["rule", "heading", "heading", "note", "table", "note"]);
    }
}
