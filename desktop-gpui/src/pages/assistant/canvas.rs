//! A page of the canvas drawn with the kit: headings, text, indicators and tables, filled with
//! the values the service read from the shop's data.

use std::rc::Rc;

use motodesk_client::assistant::page::{Block, Cell, Column as DataColumn, Page, Table};
use motodesk_ui::gpui::prelude::FluentBuilder as _;
use motodesk_ui::gpui::*;
use motodesk_ui::*;

use crate::format::{date, euros, integer};

/// A longer table scrolls inside its own frame, and draws only the rows on screen.
const ROWS_SHOWN_AT_ONCE: usize = 12;
/// A wider table scrolls sideways, each column keeping a readable width.
const COLUMNS_THAT_FIT: usize = 5;

/// One value as it is read, according to its column.
pub fn written(cell: &Cell, column: &DataColumn) -> String {
    match cell {
        Cell::Empty => "—".to_string(),
        Cell::Client { label, .. } => label.clone(),
        Cell::Number(value) => match column.kind.as_str() {
            "money" => euros(*value),
            "flag" => (if *value == 0 { "Non" } else { "Oui" }).to_string(),
            _ => integer(*value),
        },
        Cell::Text(text) if column.kind == "date" => date(text),
        // A month taken from a date: « 2026-10 ».
        Cell::Text(text) if column.name.ends_with("_month") => match text.split_once('-') {
            Some((year, month)) => format!("{month}/{year}"),
            None => text.clone(),
        },
        Cell::Text(text) => text.clone(),
    }
}

/// The line under a table: how much it holds, and what its columns add up to.
pub fn footnote(table: &Table) -> String {
    let listed = table.rows.len() as i64;
    let mut parts = vec![match table.row_count {
        0 => "Aucune ligne".to_string(),
        1 => "1 ligne".to_string(),
        count if count > listed => format!("{} premières lignes sur {}", integer(listed), integer(count)),
        count => format!("{} lignes", integer(count)),
    }];
    for (column, total) in table.columns.iter().zip(&table.totals) {
        if let Some(total) = total.filter(|_| table.row_count > 1) {
            let total = if column.kind == "money" { euros(total) } else { integer(total) };
            parts.push(format!("{} : {total}", column.label));
        }
    }
    parts.join(" · ")
}

fn table_block(id: SharedString, title: Option<&str>, columns: &[String], table: &Table, cx: &mut App) -> AnyElement {
    let theme = cx.ui();
    let (c, m) = (theme.colors, theme.m);
    let shown: Vec<usize> = columns.iter().filter_map(|name| table.column(name)).collect();
    let headers = shown
        .iter()
        .map(|&at| {
            let column = &table.columns[at];
            let header = Column::new(column.label.clone());
            // What has a known length keeps it; names and free text share the rest.
            match column.kind.as_str() {
                "money" => header.fixed(px(150.)).right(),
                "integer" => header.fixed(px(100.)).right(),
                "date" | "flag" => header.fixed(px(120.)),
                _ if column.name.ends_with("phone") => header.fixed(px(150.)),
                "client" => header.flex(2.),
                _ => header.flex(1.5),
            }
        })
        .collect();
    let cells: Rc<Vec<Vec<SharedString>>> = Rc::new(
        table
            .rows
            .iter()
            .map(|row| shown.iter().map(|&at| written(row.get(at).unwrap_or(&Cell::Empty), &table.columns[at]).into()).collect())
            .collect(),
    );
    let rows = cells.len();
    let data = DataTable::new(ElementId::Name(id), headers, rows, move |row, column, _, _| {
        div().one_line().child(cells.get(row).and_then(|row| row.get(column)).cloned().unwrap_or_default()).into_any_element()
    })
    .compact()
    .when(shown.len() > COLUMNS_THAT_FIT, DataTable::scroll_x);
    let framed = if rows <= ROWS_SHOWN_AT_ONCE {
        div().child(data.auto_height())
    } else {
        div().h(px(440.)).child(data)
    };
    col()
        .gap(m.space_1)
        .when_some(title, |this, title| this.child(Heading::new(title.to_string()).size(HeadingSize::Sm)))
        .child(div().fs(m.fs_xs).text_color(c.text_muted).child(table.description.clone()))
        .child(framed.border_1().border_color(c.border))
        .child(div().fs(m.fs_xs).text_color(c.text_muted).child(footnote(table)))
        .into_any_element()
}

/// The whole page. `link` opens what a text points at.
pub fn page(id: &str, page: &Page, link: fn(&str, &mut App), cx: &mut App) -> AnyElement {
    let m = cx.ui().m;
    let mut blocks = Vec::new();
    for (index, block) in page.blocks.iter().enumerate() {
        let key: SharedString = format!("assistant-page-{id}-{index}").into();
        blocks.push(match block {
            Block::Heading { text } => Heading::new(text.clone()).into_any_element(),
            Block::Text { markdown } => Prose::new(ElementId::Name(key), markdown.clone()).on_link(move |url, _, cx| link(url, cx)).into_any_element(),
            Block::Kpis { items } => row()
                .flex_wrap()
                .items_stretch()
                .gap(m.space_3)
                .children(items.iter().map(|item| {
                    let value = if item.kind == "money" { euros(item.value) } else { integer(item.value) };
                    div().flex_1().min_w(px(160.)).child(KpiTile::new(item.label.clone(), value))
                }))
                .into_any_element(),
            Block::Table { source, title, columns } => match page.table(source) {
                Some(table) => table_block(key, title.as_deref(), columns, table, cx),
                None => continue,
            },
        });
    }
    col().gap(m.space_4).children(blocks).into_any_element()
}

#[cfg(test)]
mod tests {
    // Not `super::*`: it would bring in GPUI's own `test` attribute in place of Rust's.
    use motodesk_client::assistant::page::{Cell, Column, Table};

    use super::{footnote, written};

    fn column(name: &str, kind: &str) -> Column {
        Column { name: name.into(), label: name.to_uppercase(), kind: kind.into() }
    }

    #[test]
    fn values_read_according_to_their_column() {
        let money = written(&Cell::Number(124_000), &column("total", "money"));
        assert!(money.ends_with('€') && money.contains("240,00"), "{money}");
        assert_eq!(written(&Cell::Number(1), &column("validated", "flag")), "Oui");
        assert_eq!(written(&Cell::Number(3), &column("vehicles", "integer")), "3");
        assert_eq!(written(&Cell::Text("2026-10-02".into()), &column("date", "date")), "02/10/2026");
        assert_eq!(written(&Cell::Text("2026-10".into()), &column("date_month", "text")), "10/2026");
        assert_eq!(written(&Cell::Client { id: "c1".into(), label: "Dupont Jean".into() }, &column("client", "client")), "Dupont Jean");
        assert_eq!(written(&Cell::Empty, &column("phone", "text")), "—");
    }

    #[test]
    fn the_footnote_counts_what_is_listed_and_adds_up_all_of_it() {
        let mut table = Table {
            columns: vec![column("client", "client"), column("n", "integer")],
            rows: vec![vec![Cell::Empty, Cell::Number(2)]],
            row_count: 3,
            totals: vec![None, Some(7)],
            ..Default::default()
        };
        assert_eq!(footnote(&table), "1 premières lignes sur 3 · N : 7");
        table.row_count = 1;
        assert_eq!(footnote(&table), "1 ligne");
        table.row_count = 0;
        table.rows.clear();
        assert_eq!(footnote(&table), "Aucune ligne");
    }
}
