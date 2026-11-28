//! A page of the canvas drawn with the kit, filled with the values the service read from the
//! shop's data. What changes the assistant (sorting a table, answering a question) goes through
//! [`Handlers`]; opening a record or an address is the app's, whatever the page.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use motodesk_client::assistant::page::{Block, Cell, ChartStyle, Change, Column as DataColumn, Decision, Made, Page, Table, Tone};
use motodesk_ui::gpui::prelude::FluentBuilder as _;
use motodesk_ui::gpui::*;
use motodesk_ui::*;

use crate::format::{date, euros, integer, number};
use crate::router::{self, Router};

/// A longer table scrolls inside its own frame, and draws only the rows on screen.
const ROWS_SHOWN_AT_ONCE: usize = 12;
/// A wider table scrolls sideways, each column keeping a readable width.
const COLUMNS_THAT_FIT: usize = 5;

/// What the canvas keeps about what is on it.
#[derive(Default)]
pub struct View {
    /// The column each table is sorted by, and whether downwards.
    pub sorted: HashMap<String, (usize, bool)>,
    /// What the rows of the tables must contain.
    pub query: String,
    /// The pictures read so far, by file identifier ("" for the logo); `None`: unreadable.
    pub pictures: HashMap<String, Option<Arc<Image>>>,
    /// The documents looked at, by sale: their sheets, or why they cannot be shown. `None`:
    /// being read.
    pub documents: HashMap<String, Option<Result<Vec<Sheet>, String>>>,
    /// The room a document has across the canvas, as the window now is.
    pub room: f32,
    /// The proposal being decided: its buttons wait.
    pub deciding: Option<String>,
}

/// How wide a document is shown, whichever way its sheet is turned: what fits, within what stays
/// readable.
pub fn document_width(room: f32) -> f32 {
    room.clamp(360.0, 760.0)
}

/// A sheet of a document: its size in millimetres, and what is drawn on it.
#[derive(Clone)]
pub struct Sheet {
    pub width: f32,
    pub height: f32,
    pub shapes: Vec<PageShape>,
}

type Act<T> = Rc<dyn Fn(T, &mut Window, &mut App)>;

/// What a click on the canvas does.
#[derive(Clone)]
pub struct Handlers {
    pub sort: Act<(String, usize)>,
    pub answer: Act<String>,
    /// Save a table as a spreadsheet: the answer, its columns shown, the name of the file.
    pub spreadsheet: Act<(String, Vec<String>, String)>,
    pub copy: Act<String>,
    /// Confirm (`true`) or refuse a proposal.
    pub decide: Act<(String, bool)>,
}

/// Open a screen of the app, with a panel on it for one record.
pub fn open((screen, panel): (&'static str, Option<String>), cx: &mut App) {
    Router::global(cx).update(cx, |router, cx| match panel {
        Some(panel) => router.go_with(screen, [("panel", panel.as_str())], cx),
        None => router.go(screen, cx),
    })
}

/// Ask before opening a web address: the text that holds it comes from a model.
pub fn ask_web(address: String, window: &mut Window, cx: &mut App) {
    Confirm::new("Ouvrir ce site ?", format!("Ce lien mène à {} :\n{address}", site(&address)))
        .confirm_label("Ouvrir")
        .open(window, cx, move |_, cx| cx.open_url(&address));
}

/// Where a record is looked at: the screen, and the panel on it.
pub fn opens(kind: &str, id: &str) -> Option<(&'static str, Option<String>)> {
    let panel = |screen, name: &str| Some((screen, Some(format!("{name}:{id}"))));
    match kind {
        "client" => panel(router::CLIENTS, "client"),
        "vehicle" => panel(router::CLIENTS, "vehicle"),
        "product" => panel(router::STOCK, "product"),
        "sale" => panel(router::SALES, "sale"),
        "order" => panel(router::ATELIER, "order"),
        "supplier" => Some((router::STOCK, None)),
        "file" => Some((router::SHARED, None)),
        _ => None,
    }
}

/// One value as it is read, according to its column.
pub fn written(cell: &Cell, column: &DataColumn) -> String {
    match cell {
        Cell::Empty => "—".to_string(),
        Cell::Record { label, .. } => label.clone(),
        Cell::Number(value) => match column.kind.as_str() {
            "money" => euros(*value),
            "flag" => (if *value == 0 { "Non" } else { "Oui" }).to_string(),
            "year" => value.to_string(),
            "quantity" => number(*value as f64 / 1000.0),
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

/// A sum as it is read.
fn total_written(total: i64, column: &DataColumn) -> String {
    written(&Cell::Number(total), column)
}

/// The line under a table: how much it holds, and what the columns shown add up to.
pub fn footnote(table: &Table, shown: &[usize]) -> String {
    let listed = table.rows.len() as i64;
    let mut parts = vec![match table.row_count {
        0 => "Aucune ligne".to_string(),
        1 => "1 ligne".to_string(),
        count if count > listed => format!("{} premières lignes sur {}", integer(listed), integer(count)),
        count => format!("{} lignes", integer(count)),
    }];
    for (index, (column, total)) in table.columns.iter().zip(&table.totals).enumerate() {
        if let Some(total) = total.filter(|_| table.row_count > 1 && shown.contains(&index)) {
            parts.push(format!("{} : {}", column.label, total_written(total, column)));
        }
    }
    parts.join(" · ")
}

/// The rows to show, by their place in the answer: those that contain what is searched, in the
/// order asked for. Empty values stay last whichever way the column is sorted.
pub fn ordered(table: &Table, query: &str, sorted: Option<(usize, bool)>) -> Vec<usize> {
    let query = query.trim().to_lowercase();
    let mut rows: Vec<usize> = (0..table.rows.len())
        .filter(|&row| {
            query.is_empty()
                || table.rows[row].iter().zip(&table.columns).any(|(cell, column)| written(cell, column).to_lowercase().contains(&query))
        })
        .collect();
    if let Some((column, down)) = sorted {
        rows.sort_by(|&a, &b| {
            let (a, b) = (table.rows[a].get(column), table.rows[b].get(column));
            let order = match (a, b) {
                (Some(Cell::Number(a)), Some(Cell::Number(b))) => a.cmp(b),
                (Some(Cell::Text(a)), Some(Cell::Text(b))) => a.to_lowercase().cmp(&b.to_lowercase()),
                (Some(Cell::Record { label: a, .. }), Some(Cell::Record { label: b, .. })) => a.to_lowercase().cmp(&b.to_lowercase()),
                (Some(Cell::Empty) | None, Some(Cell::Empty) | None) => return std::cmp::Ordering::Equal,
                (Some(Cell::Empty) | None, _) => return std::cmp::Ordering::Greater,
                (_, Some(Cell::Empty) | None) => return std::cmp::Ordering::Less,
                _ => std::cmp::Ordering::Equal,
            };
            if down { order.reverse() } else { order }
        });
    }
    rows
}

/// What a row opens: its first record among the columns shown.
fn row_opens(table: &Table, shown: &[usize], row: usize) -> Option<(&'static str, Option<String>)> {
    shown.iter().find_map(|&at| match table.rows.get(row)?.get(at)? {
        Cell::Record { id, .. } => opens(&table.columns[at].kind, id),
        _ => None,
    })
}

/// The chart's points: the names of one column, the values of another.
pub fn points(table: &Table, label: &str, value: &str) -> Vec<ChartPoint> {
    let (Some(label), Some(value)) = (table.column(label), table.column(value)) else { return Vec::new() };
    let column = &table.columns[value];
    let scale = match column.kind.as_str() {
        "money" => 100.0,
        "quantity" => 1000.0,
        _ => 1.0,
    };
    table
        .rows
        .iter()
        .filter_map(|row| {
            let Cell::Number(number) = row.get(value)? else { return None };
            Some(ChartPoint::new(written(row.get(label)?, &table.columns[label]), *number as f64 / scale, written(row.get(value)?, column)))
        })
        .collect()
}

/// The site an address leads to, to be read before it is opened.
pub fn site(address: &str) -> &str {
    let rest = address.split_once("://").map_or(address, |(_, rest)| rest);
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    host.rsplit('@').next().unwrap_or(host)
}

struct Drawing<'a> {
    page: &'a Page,
    view: &'a View,
    handlers: &'a Handlers,
    id: &'a str,
}

fn muted(text: impl Into<SharedString>, cx: &App) -> Div {
    let theme = cx.ui();
    div().fs(theme.m.fs_xs).text_color(theme.colors.text_muted).child(text.into())
}

fn titled(title: Option<&str>, body: impl IntoElement, cx: &App) -> AnyElement {
    col()
        .gap(cx.ui().m.space_2)
        .when_some(title, |this, title| this.child(Heading::new(title.to_string()).size(HeadingSize::Sm)))
        .child(body)
        .into_any_element()
}

impl Drawing<'_> {
    fn table(&self, key: String, source: &str, title: Option<&str>, columns: &[String], table: &Table, cx: &mut App) -> AnyElement {
        let id = key.clone();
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
                    "integer" | "number" | "quantity" | "year" => header.fixed(px(110.)).right(),
                    "date" | "flag" => header.fixed(px(120.)),
                    _ if column.name.ends_with("phone") => header.fixed(px(150.)),
                    "client" => header.flex(2.),
                    _ => header.flex(1.5),
                }
            })
            .collect();
        let sorted = self.view.sorted.get(&key).copied();
        let order = ordered(table, &self.view.query, sorted.and_then(|(at, down)| shown.get(at).map(|&column| (column, down))));
        let cells: Rc<Vec<Vec<SharedString>>> = Rc::new(
            order
                .iter()
                .map(|&row| shown.iter().map(|&at| written(table.rows[row].get(at).unwrap_or(&Cell::Empty), &table.columns[at]).into()).collect())
                .collect(),
        );
        let targets: Vec<Option<(&'static str, Option<String>)>> = order.iter().map(|&row| row_opens(table, &shown, row)).collect();
        let rows = cells.len();
        let (sort, name) = (self.handlers.sort.clone(), key.clone());
        let clickable = targets.iter().any(Option::is_some);
        let data = DataTable::new(ElementId::Name(key.into()), headers, rows, move |row, column, _, _| {
            div().one_line().child(cells.get(row).and_then(|row| row.get(column)).cloned().unwrap_or_default()).into_any_element()
        })
        .compact()
        .sortable(sorted, move |column, window, cx| sort((name.clone(), *column), window, cx))
        .when(clickable, |this| {
            this.on_row_click(move |row, _, cx| {
                if let Some(Some(target)) = targets.get(*row) {
                    open(target.clone(), cx);
                }
            })
        })
        .when(shown.len() > COLUMNS_THAT_FIT, DataTable::scroll_x);
        let framed = if rows <= ROWS_SHOWN_AT_ONCE { div().child(data.auto_height()) } else { div().h(px(440.)).child(data) };
        let mut note = footnote(table, &shown);
        if !self.view.query.trim().is_empty() {
            note = format!("{rows} trouvée(s) parmi les lignes affichées · {note}");
        }
        let (save, source, names) = (self.handlers.spreadsheet.clone(), source.to_string(), columns.to_vec());
        let named = title.map(str::to_string).unwrap_or_else(|| self.page.title.clone());
        let csv = Button::new(SharedString::from(format!("{id}-csv")))
            .link()
            .small()
            .icon(IconName::Download)
            .label("CSV")
            .on_click(move |_, window, cx| save((source.clone(), names.clone(), named.clone()), window, cx));
        col()
            .gap(m.space_1)
            .when_some(title, |this, title| this.child(Heading::new(title.to_string()).size(HeadingSize::Sm)))
            .child(row().gap(m.space_2).items_end().child(muted(table.description.clone(), cx).flex_1().min_w_0()).child(csv))
            .child(framed.border_1().border_color(c.border))
            .child(muted(note, cx))
            .into_any_element()
    }

    /// One row, field by field, with a button for each record it points at.
    fn card(&self, title: Option<&str>, table: &Table, row: usize, key: &str, cx: &mut App) -> AnyElement {
        let theme = cx.ui();
        let (c, m) = (theme.colors, theme.m);
        let Some(cells) = table.rows.get(row) else {
            return titled(title, muted("Cette ligne n'existe plus.", cx), cx);
        };
        let items = table.columns.iter().zip(cells).map(|(column, cell)| InfoItem::new(column.label.clone(), Some(written(cell, column)))).collect();
        let buttons: Vec<Button> = table
            .columns
            .iter()
            .zip(cells)
            .enumerate()
            .filter_map(|(index, (column, cell))| {
                let Cell::Record { id, label } = cell else { return None };
                let target = opens(&column.kind, id)?;
                Some(
                    Button::new(SharedString::from(format!("{key}-open-{index}")))
                        .small()
                        .icon(IconName::ExternalLink)
                        .label(format!("Ouvrir {label}"))
                        .on_click(move |_, _, cx| open(target.clone(), cx)),
                )
            })
            .collect();
        let body = col()
            .gap(m.space_3)
            .p(m.space_4)
            .bg(c.bg_surface)
            .border_1()
            .border_color(c.border)
            .child(InfoList::new(items))
            .child(row_of(buttons, m.space_2));
        titled(title, body, cx)
    }

    fn timeline(&self, title: Option<&str>, table: &Table, columns: (&str, &str, Option<&str>), cx: &mut App) -> AnyElement {
        let theme = cx.ui();
        let (c, m) = (theme.colors, theme.m);
        let at = |name: &str| table.column(name);
        let value = |row: &[Cell], column: Option<usize>| {
            column.and_then(|i| row.get(i).map(|cell| written(cell, &table.columns[i]))).unwrap_or_default()
        };
        let (day, label, detail) = (at(columns.0), at(columns.1), columns.2.and_then(at));
        let entries = table.rows.iter().map(|row| {
            line(value(row, day), value(row, label), detail.map(|_| value(row, detail)), c.border_subtle, m)
        });
        titled(title, col().children(entries), cx)
    }

    /// What would change, every value whole, and the two buttons; then what happened.
    #[allow(clippy::too_many_arguments)]
    fn proposal(
        &self,
        id: &str,
        title: &str,
        changes: &[Change],
        status: Decision,
        error: Option<&str>,
        record: Option<&Made>,
        cx: &mut App,
    ) -> AnyElement {
        let theme = cx.ui();
        let (c, m) = (theme.colors, theme.m);
        let editing = changes.iter().any(|change| change.before.is_some());
        let cell = |text: String| div().flex_1().min_w_0().child(text);
        let named = |text: String| div().flex_none().w(px(160.)).text_color(c.text_muted).child(text);
        let line = || row().items_start().gap(m.space_3).px(m.space_4).py(m.space_2).border_b_1().border_color(c.border_subtle).fs(m.fs_sm);
        let head = editing.then(|| {
            line()
                .font_weight(FontWeight::SEMIBOLD)
                .child(named(String::new()))
                .child(cell("Avant".into()))
                .child(cell("Après".into()))
        });
        let lines = changes.iter().map(|change| {
            line()
                .child(named(change.label.clone()))
                .when(editing, |this| this.child(cell(change.before.clone().unwrap_or_default()).text_color(c.text_muted)))
                .child(cell(change.after.clone()).font_weight(FontWeight::SEMIBOLD))
        });
        let table = col().bg(c.bg_surface).border_1().border_color(c.border).when_some(head, |this, head| this.child(head)).children(lines);
        let foot: AnyElement = match status {
            Decision::Pending => {
                let busy = self.view.deciding.is_some();
                let choose = |confirm: bool| {
                    let (decide, id) = (self.handlers.decide.clone(), id.to_string());
                    move |_: &ClickEvent, window: &mut Window, cx: &mut App| decide((id.clone(), confirm), window, cx)
                };
                let buttons = row()
                    .gap(m.space_2)
                    .justify_end()
                    .child(Button::new(SharedString::from(format!("proposal-{id}-no"))).label("Refuser").disabled(busy).on_click(choose(false)))
                    .child(
                        Button::new(SharedString::from(format!("proposal-{id}-yes")))
                            .primary()
                            .label("Confirmer")
                            .loading(self.view.deciding.as_deref() == Some(id))
                            .disabled(busy)
                            .on_click(choose(true)),
                    );
                col()
                    .gap(m.space_2)
                    .child(div().fs(m.fs_xs).text_color(c.text_muted).child("Rien n'est écrit tant que vous n'avez pas confirmé."))
                    .child(buttons)
                    .into_any_element()
            }
            Decision::Applied => {
                let target = record.and_then(|made| opens(&made.kind, &made.id).map(|target| (made.label.clone(), target)));
                col()
                    .gap(m.space_2)
                    .items_start()
                    .child(Alert::success().child("Fait."))
                    .when_some(target, |this, (label, target)| {
                        this.child(
                            Button::new(SharedString::from(format!("proposal-{id}-open")))
                                .small()
                                .icon(IconName::ExternalLink)
                                .label(format!("Ouvrir {label}"))
                                .on_click(move |_, _, cx| open(target.clone(), cx)),
                        )
                    })
                    .into_any_element()
            }
            Decision::Rejected => Alert::info().child("Refusée : rien n'a été modifié.").into_any_element(),
            Decision::Failed => Alert::danger().title("Rien n'a été modifié").child(error.unwrap_or_default().to_string()).into_any_element(),
        };
        col().gap(m.space_3).child(Heading::new(title.to_string()).size(HeadingSize::Sm)).child(table).child(foot).into_any_element()
    }

    /// A document as it looks, to be read: printing it stays on the sales screen, where the
    /// print is traced.
    fn document(&self, sale: &str, name: &str, key: &str, cx: &mut App) -> AnyElement {
        let m = cx.ui().m;
        let body: AnyElement = match self.view.documents.get(sale).and_then(Option::as_ref) {
            None => Spinner::new().into_any_element(),
            Some(Err(why)) => muted(why.clone(), cx).into_any_element(),
            Some(Ok(sheets)) => col()
                .gap(m.space_3)
                .items_start()
                .children(sheets.iter().enumerate().map(|(index, sheet)| {
                    let id = ElementId::Name(format!("{key}-sheet-{index}").into());
                    let scale = document_width(self.view.room) / sheet.width.max(1.0);
                    PageView::new(id, sheet.width, sheet.height, scale).shapes(sheet.shapes.clone())
                }))
                .into_any_element(),
        };
        let target = opens("sale", sale);
        col()
            .gap(m.space_2)
            .items_start()
            .child(Heading::new(format!("{name} — aperçu")).size(HeadingSize::Sm))
            .child(body)
            .when_some(target, |this, target| {
                this.child(
                    Button::new(SharedString::from(format!("{key}-print")))
                        .small()
                        .icon(IconName::Printer)
                        .label("Ouvrir dans Ventes pour imprimer")
                        .on_click(move |_, _, cx| open(target.clone(), cx)),
                )
            })
            .into_any_element()
    }

    fn picture(&self, file: &Option<String>, caption: Option<&str>, cx: &mut App) -> AnyElement {
        let key = file.clone().unwrap_or_default();
        let body: AnyElement = match self.view.pictures.get(&key) {
            None => Spinner::new().into_any_element(),
            Some(None) => muted("Cette image ne peut pas être affichée.", cx).into_any_element(),
            Some(Some(image)) => Picture::new(Some(image.clone())).side(px(320.)).into_any_element(),
        };
        col().gap(cx.ui().m.space_1).items_start().child(body).when_some(caption, |this, caption| this.child(muted(caption.to_string(), cx))).into_any_element()
    }

    fn block(&self, block: &Block, key: String, cx: &mut App) -> Option<AnyElement> {
        let m = cx.ui().m;
        let source = |name: &str| self.page.table(name);
        Some(match block {
            Block::Heading { text } => Heading::new(text.clone()).into_any_element(),
            Block::Text { markdown } => {
                let (copy, text) = (self.handlers.copy.clone(), markdown.clone());
                col()
                    .gap(m.space_1)
                    .items_start()
                    .child(Prose::new(ElementId::Name(key.clone().into()), markdown.clone()).ask_before_web().on_link(follow))
                    .child(
                        Button::new(SharedString::from(format!("{key}-copy")))
                            .link()
                            .small()
                            .icon(IconName::Copy)
                            .label("Copier")
                            .on_click(move |_, window, cx| copy(text.clone(), window, cx)),
                    )
                    .into_any_element()
            }
            Block::Callout { tone, text } => {
                let alert = match tone {
                    Tone::Info => Alert::info(),
                    Tone::Success => Alert::success(),
                    Tone::Warning => Alert::warning(),
                };
                alert.child(text.clone()).into_any_element()
            }
            Block::Divider => Divider::horizontal().into_any_element(),
            Block::Kpis { items } => row()
                .flex_wrap()
                .items_stretch()
                .gap(m.space_3)
                .children(items.iter().map(|item| {
                    let value = match item.kind.as_str() {
                        "money" => euros(item.value),
                        "quantity" => number(item.value as f64 / 1000.0),
                        _ => integer(item.value),
                    };
                    div().flex_1().min_w(px(160.)).child(KpiTile::new(item.label.clone(), value))
                }))
                .into_any_element(),
            Block::Table { source: name, title, columns } => self.table(key, name, title.as_deref(), columns, source(name)?, cx),
            Block::Chart { style, source: name, title, label, value } => {
                let table = source(name)?;
                let kind = match style {
                    ChartStyle::Bar => ChartKind::Bar,
                    ChartStyle::Line => ChartKind::Line,
                    ChartStyle::Donut => ChartKind::Donut,
                };
                let chart = Chart::new(ElementId::Name(key.into()), kind, points(table, label, value));
                titled(title.as_deref(), col().gap(m.space_1).child(muted(table.description.clone(), cx)).child(chart), cx)
            }
            Block::Card { source: name, row, title } => self.card(title.as_deref(), source(name)?, *row, &key, cx),
            Block::Timeline { source: name, title, date, label, detail } => {
                self.timeline(title.as_deref(), source(name)?, (date, label, detail.as_deref()), cx)
            }
            Block::Links { items } => col()
                .gap(m.space_1)
                .items_start()
                .children(items.iter().enumerate().map(|(index, link)| {
                    let button = Button::new(SharedString::from(format!("{key}-link-{index}"))).link();
                    match link.target.strip_prefix("#/").and_then(screen) {
                        Some(screen) => button.icon(IconName::ArrowRight).label(link.label.clone()).on_click(move |_, _, cx| open((screen, None), cx)),
                        None => {
                            let target = link.target.clone();
                            button
                                .icon(IconName::ExternalLink)
                                .label(format!("{} — {}", link.label, site(&link.target)))
                                .on_click(move |_, window, cx| ask_web(target.clone(), window, cx))
                        }
                    }
                }))
                .into_any_element(),
            Block::Image { file, caption } => self.picture(file, caption.as_deref(), cx),
            Block::Question { question, choices } => {
                let buttons: Vec<Button> = choices
                    .iter()
                    .enumerate()
                    .map(|(index, choice)| {
                        let (answer, said) = (self.handlers.answer.clone(), choice.clone());
                        Button::new(SharedString::from(format!("{key}-choice-{index}")))
                            .label(choice.clone())
                            .on_click(move |_, window, cx| answer(said.clone(), window, cx))
                    })
                    .collect();
                col().gap(m.space_2).child(Heading::new(question.clone()).size(HeadingSize::Sm)).child(row_of(buttons, m.space_2)).into_any_element()
            }
            Block::Document { sale, name } => self.document(sale, name, &key, cx),
            Block::Proposal { id, title, changes, status, error, record } => {
                self.proposal(id, title, changes, *status, error.as_deref(), record.as_ref(), cx)
            }
            Block::Columns { columns } => row()
                .gap(m.space_4)
                .items_start()
                .flex_wrap()
                .children(columns.iter().enumerate().map(|(index, blocks)| {
                    col().flex_1().min_w(px(280.)).gap(m.space_4).children(self.blocks(blocks, &format!("{key}-{index}"), cx))
                }))
                .into_any_element(),
        })
    }

    fn blocks(&self, blocks: &[Block], prefix: &str, cx: &mut App) -> Vec<AnyElement> {
        blocks.iter().enumerate().filter_map(|(index, block)| self.block(block, format!("{prefix}-{index}"), cx)).collect()
    }
}

fn row_of(buttons: Vec<Button>, gap: Pixels) -> Div {
    row().flex_wrap().gap(gap).children(buttons)
}

/// One entry of a timeline.
fn line(day: String, label: String, detail: Option<String>, rule: Hsla, m: Metrics) -> Div {
    row()
        .items_start()
        .gap(m.space_3)
        .py(m.space_2)
        .border_b_1()
        .border_color(rule)
        .child(div().flex_none().w(px(96.)).fs(m.fs_sm).font_weight(FontWeight::SEMIBOLD).child(day))
        .child(col().flex_1().min_w_0().fs(m.fs_sm).child(label).when_some(detail, |this, detail| this.child(detail)))
}

/// A screen of the app a link names.
pub fn screen(id: &str) -> Option<&'static str> {
    super::LINKABLE.into_iter().find(|known| *known == id)
}

/// A link of a text the model wrote: a screen of the app, or a web address asked about first.
/// Anything else (a file, another scheme) is not followed.
pub fn follow(url: &str, window: &mut Window, cx: &mut App) {
    match url.strip_prefix("#/").and_then(screen) {
        Some(screen) => open((screen, None), cx),
        None if url.starts_with("https://") || url.starts_with("http://") => ask_web(url.to_string(), window, cx),
        None => {}
    }
}

/// The whole page.
pub fn page(id: &str, page: &Page, view: &View, handlers: &Handlers, cx: &mut App) -> AnyElement {
    let m = cx.ui().m;
    let drawing = Drawing { page, view, handlers, id };
    let blocks = drawing.blocks(&page.blocks, &format!("assistant-page-{}", drawing.id), cx);
    col().gap(m.space_4).children(blocks).into_any_element()
}

/// The files a page shows ("" for the logo).
pub fn pictures(blocks: &[Block], into: &mut Vec<String>) {
    for block in blocks {
        match block {
            Block::Image { file, .. } => into.push(file.clone().unwrap_or_default()),
            Block::Columns { columns } => columns.iter().for_each(|column| pictures(column, into)),
            _ => {}
        }
    }
}

/// The sales whose documents a page shows.
pub fn documents(blocks: &[Block], into: &mut Vec<String>) {
    for block in blocks {
        match block {
            Block::Document { sale, .. } => into.push(sale.clone()),
            Block::Columns { columns } => columns.iter().for_each(|column| documents(column, into)),
            _ => {}
        }
    }
}

/// Whether a page holds a table long enough to be searched.
pub fn searchable(page: &Page) -> bool {
    page.sources.values().any(|source| source.table.rows.len() > ROWS_SHOWN_AT_ONCE)
}

#[cfg(test)]
mod tests {
    // Not `super::*`: it would bring in GPUI's own `test` attribute in place of Rust's.
    use motodesk_client::assistant::page::{Cell, Column, Table};

    use super::{document_width, footnote, opens, ordered, points, site, written};

    fn column(name: &str, kind: &str) -> Column {
        Column { name: name.into(), label: name.to_uppercase(), kind: kind.into() }
    }

    fn who(id: &str, label: &str) -> Cell {
        Cell::Record { id: id.into(), label: label.into() }
    }

    #[test]
    fn values_read_according_to_their_column() {
        let money = written(&Cell::Number(124_000), &column("total", "money"));
        assert!(money.ends_with('€') && money.contains("240,00"), "{money}");
        assert_eq!(written(&Cell::Number(1), &column("validated", "flag")), "Oui");
        assert_eq!(written(&Cell::Number(3), &column("vehicles", "integer")), "3");
        assert_eq!(written(&Cell::Number(2026), &column("year", "year")), "2026");
        assert_eq!(written(&Cell::Number(1500), &column("stock", "quantity")), "1,5");
        assert_eq!(written(&Cell::Text("2026-10-02".into()), &column("date", "date")), "02/10/2026");
        assert_eq!(written(&Cell::Text("2026-10".into()), &column("date_month", "text")), "10/2026");
        assert_eq!(written(&who("c1", "Dupont Jean"), &column("client", "client")), "Dupont Jean");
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
        assert_eq!(footnote(&table, &[0, 1]), "1 premières lignes sur 3 · N : 7");
        assert_eq!(footnote(&table, &[0]), "1 premières lignes sur 3", "a column not shown is not added up");
        table.row_count = 1;
        assert_eq!(footnote(&table, &[0, 1]), "1 ligne");
        table.row_count = 0;
        table.rows.clear();
        assert_eq!(footnote(&table, &[0, 1]), "Aucune ligne");
    }

    #[test]
    fn rows_are_searched_and_sorted_with_empty_values_last() {
        let table = Table {
            columns: vec![column("client", "client"), column("total", "money")],
            rows: vec![
                vec![who("1", "Martin"), Cell::Number(300)],
                vec![who("2", "dupont"), Cell::Empty],
                vec![who("3", "Petit"), Cell::Number(900)],
            ],
            row_count: 3,
            ..Default::default()
        };
        assert_eq!(ordered(&table, "", None), [0, 1, 2]);
        assert_eq!(ordered(&table, "", Some((0, false))), [1, 0, 2]);
        assert_eq!(ordered(&table, "", Some((1, true))), [2, 0, 1]);
        assert_eq!(ordered(&table, "", Some((1, false))), [0, 2, 1]);
        assert_eq!(ordered(&table, " PET ", None), [2]);
        assert_eq!(ordered(&table, "9,00", None), [2], "as it is read, not as it is stored");
        let drawn = points(&table, "client", "total");
        assert_eq!(drawn.iter().map(|p| (p.label.to_string(), p.value)).collect::<Vec<_>>(), [("Martin".to_string(), 3.0), ("Petit".to_string(), 9.0)]);
    }

    #[test]
    fn a_document_fits_the_room_it_has() {
        assert_eq!(document_width(445.0), 445.0);
        assert_eq!(document_width(100.0), 360.0);
        assert_eq!(document_width(2000.0), 760.0);
    }

    #[test]
    fn records_open_their_screen_and_an_address_shows_its_site() {
        assert_eq!(opens("client", "c1"), Some(("clients", Some("client:c1".to_string()))));
        assert_eq!(opens("sale", "s1"), Some(("sales", Some("sale:s1".to_string()))));
        assert_eq!(opens("money", "x"), None);
        assert_eq!(site("https://openrouter.ai/keys?x=1"), "openrouter.ai");
        assert_eq!(site("https://motodesk.fr@exemple.test/a"), "exemple.test", "what comes before @ is not the site");
    }
}
