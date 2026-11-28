//! A page of the assistant written on paper: titles, paragraphs, indicators, long tables over
//! as many sheets as they need, bars. The sheets are the shapes the app's own PDF writer takes.
//!
//! Everything arrives already written (figures as text), so the paper says what the screen says.

use crate::templates::metrics::{latin1_byte, line_height, text_width, wrap};
use crate::templates::render::{PageDrawing, Pictures, Rgb, Shape};
use crate::templates::pdf;

#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    Heading(String),
    /// Plain text; blank lines separate paragraphs.
    Paragraph(String),
    /// A line of small grey text: what a table was asked, how much it holds.
    Note(String),
    /// (label, value) side by side.
    Figures(Vec<(String, String)>),
    Table { columns: Vec<Column>, rows: Vec<Vec<String>> },
    /// (name, value, as written): one bar each, longest first as given.
    Bars(Vec<(String, f64, String)>),
    Rule,
    /// A picture of [`Report::pictures`], at most this many millimetres high.
    Picture { source: String, height: f64 },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Column {
    pub label: String,
    /// Written against the right edge: amounts and counts.
    pub right: bool,
    /// A width of its own, in millimetres; without one, what is left is shared.
    pub width: Option<f64>,
}

pub struct Report {
    pub title: String,
    /// Under the title: the shop, the day it was made.
    pub subtitle: String,
    pub blocks: Vec<Block>,
    pub pictures: Pictures,
}

const MARGIN: f64 = 15.0;
const SHORT: f64 = 210.0;
const LONG: f64 = 297.0;
/// A table with more columns than this turns the sheets on their side.
const UPRIGHT_COLUMNS: usize = 6;

const INK: Rgb = Rgb::new(0x1a, 0x1a, 0x1a);
const MUTED: Rgb = Rgb::new(0x66, 0x66, 0x66);
const RULE: Rgb = Rgb::new(0xcc, 0xcc, 0xcc);
const BAND: Rgb = Rgb::new(0xf2, 0xf2, 0xf2);
const BAR: Rgb = Rgb::new(0x19, 0x76, 0xd2);

const BODY: f64 = 10.0;
const SMALL: f64 = 8.5;
const ROW: f64 = 5.6;
const PAD: f64 = 1.5;

/// Text the PDF can hold: what its character set lacks is written another way rather than as a
/// question mark.
pub fn printable(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '→' => out.push_str("->"),
            '←' => out.push_str("<-"),
            '≥' => out.push_str(">="),
            '≤' => out.push_str("<="),
            '≠' => out.push_str("!="),
            '✓' | '✔' => out.push('x'),
            '\t' => out.push(' '),
            '\n' => out.push('\n'),
            // An emoji or another sign the paper cannot show is left out.
            c if latin1_byte(c) == b'?' && c != '?' => {}
            c => out.push(c),
        }
    }
    out
}

/// The text cut to fit `width`, ending in « … » when it was cut.
fn fitted(text: &str, width: f64, size: f64, bold: bool) -> String {
    if text_width(text, size, bold) <= width {
        return text.to_string();
    }
    let mut cut: String = text.to_string();
    while !cut.is_empty() && text_width(&format!("{cut}…"), size, bold) > width {
        cut.pop();
    }
    format!("{}…", cut.trim_end())
}

struct Sheets {
    width: f64,
    height: f64,
    done: Vec<PageDrawing>,
    shapes: Vec<Shape>,
    y: f64,
}

impl Sheets {
    fn column(&self) -> f64 {
        self.width - 2.0 * MARGIN
    }

    /// The lowest line content may reach: the page number is below.
    fn floor(&self) -> f64 {
        self.height - MARGIN - 6.0
    }

    fn turn(&mut self) {
        let shapes = std::mem::take(&mut self.shapes);
        self.done.push(PageDrawing { width: self.width, height: self.height, shapes });
        self.y = MARGIN;
    }

    /// Go to the next sheet unless `height` still fits on this one.
    fn room(&mut self, height: f64) {
        if self.y + height > self.floor() && !self.shapes.is_empty() {
            self.turn();
        }
    }

    fn text(&mut self, x: f64, y: f64, text: impl Into<String>, size: f64, bold: bool, color: Rgb) {
        self.shapes.push(Shape::Text { x, y, text: text.into(), size, bold, color });
    }

    fn paragraph(&mut self, text: &str, size: f64, bold: bool, color: Rgb) {
        for line in wrap(&printable(text), self.column(), size, bold) {
            self.room(line_height(size));
            if !line.is_empty() {
                self.text(MARGIN, self.y, line, size, bold, color);
            }
            self.y += line_height(size);
        }
    }

    fn rule(&mut self, y: f64) {
        self.shapes.push(Shape::Line { x1: MARGIN, y1: y, x2: self.width - MARGIN, y2: y, color: RULE, width: 0.2 });
    }

    fn figures(&mut self, items: &[(String, String)]) {
        for row in items.chunks(4) {
            let gap = 4.0;
            let width = (self.column() - gap * 3.0) / 4.0;
            let height = 17.0;
            self.room(height);
            for (i, (label, value)) in row.iter().enumerate() {
                let x = MARGIN + i as f64 * (width + gap);
                self.shapes.push(Shape::Rect { x, y: self.y, w: width, h: height, fill: None, stroke: Some((RULE, 0.2)), dashed: false });
                self.text(x + 3.0, self.y + 2.5, fitted(&printable(label), width - 6.0, SMALL, false), SMALL, false, MUTED);
                self.text(x + 3.0, self.y + 8.0, fitted(&printable(value), width - 6.0, 13.0, true), 13.0, true, INK);
            }
            self.y += height + 3.0;
        }
    }

    fn table(&mut self, columns: &[Column], rows: &[Vec<String>]) {
        if columns.is_empty() {
            return;
        }
        let fixed: f64 = columns.iter().filter_map(|c| c.width).sum();
        let sharing = columns.iter().filter(|c| c.width.is_none()).count();
        // Fixed columns that leave too little are all narrowed alike.
        let share = if sharing == 0 { 0.0 } else { ((self.column() - fixed) / sharing as f64).max(25.0) };
        let wanted = fixed + share * sharing as f64;
        let scale = (self.column() / wanted).min(1.0);
        let widths: Vec<f64> = columns.iter().map(|c| c.width.unwrap_or(share) * scale).collect();

        let cells = |sheets: &mut Sheets, values: &[String], bold: bool| {
            let mut x = MARGIN;
            for (i, column) in columns.iter().enumerate() {
                let inside = widths[i] - 2.0 * PAD;
                let value = fitted(&printable(values.get(i).map_or("", String::as_str)), inside, SMALL, bold);
                let at = if column.right { x + widths[i] - PAD - text_width(&value, SMALL, bold) } else { x + PAD };
                sheets.text(at, sheets.y + 1.0, value, SMALL, bold, INK);
                x += widths[i];
            }
        };
        let labels: Vec<String> = columns.iter().map(|c| c.label.clone()).collect();
        let header = |sheets: &mut Sheets| {
            sheets.shapes.push(Shape::Rect { x: MARGIN, y: sheets.y, w: sheets.column(), h: ROW, fill: Some(BAND), stroke: None, dashed: false });
            cells(sheets, &labels, true);
            sheets.y += ROW;
        };
        // A heading alone at the foot of a sheet helps no one.
        self.room(ROW * 2.0);
        header(self);
        for row in rows {
            if self.y + ROW > self.floor() {
                self.turn();
                header(self);
            }
            cells(self, row, false);
            self.y += ROW;
            self.rule(self.y);
        }
        self.y += 2.0;
    }

    fn bars(&mut self, items: &[(String, f64, String)]) {
        let largest = items.iter().map(|(_, value, _)| value.abs()).fold(0.0, f64::max);
        let (name, figure) = (50.0, 32.0);
        let room = self.column() - name - figure;
        for (label, value, shown) in items {
            self.room(ROW);
            self.text(MARGIN, self.y + 1.0, fitted(&printable(label), name - PAD, SMALL, false), SMALL, false, INK);
            let long = if largest > 0.0 { room * value.abs() / largest } else { 0.0 };
            if long > 0.0 {
                self.shapes.push(Shape::Rect { x: MARGIN + name, y: self.y + 0.8, w: long, h: ROW - 1.6, fill: Some(BAR), stroke: None, dashed: false });
            }
            let shown = printable(shown);
            let at = self.width - MARGIN - text_width(&shown, SMALL, false);
            self.text(at, self.y + 1.0, shown, SMALL, false, INK);
            self.y += ROW;
        }
        self.y += 2.0;
    }

    fn picture(&mut self, source: &str, height: f64, pictures: &Pictures) {
        let Some(picture) = pictures.get(source).filter(|p| p.width > 0 && p.height > 0) else { return };
        let ratio = f64::from(picture.width) / f64::from(picture.height);
        let mut h = height.min(self.floor() - MARGIN);
        let mut w = h * ratio;
        if w > self.column() {
            w = self.column();
            h = w / ratio;
        }
        self.room(h);
        self.shapes.push(Shape::Image { x: MARGIN, y: self.y, w, h, source: source.to_string() });
        self.y += h + 3.0;
    }
}

/// The report laid on sheets, numbered.
pub fn pages(report: &Report) -> Vec<PageDrawing> {
    let wide = report.blocks.iter().any(|block| matches!(block, Block::Table { columns, .. } if columns.len() > UPRIGHT_COLUMNS));
    let (width, height) = if wide { (LONG, SHORT) } else { (SHORT, LONG) };
    let mut sheets = Sheets { width, height, done: Vec::new(), shapes: Vec::new(), y: MARGIN };

    sheets.paragraph(&report.title, 17.0, true, INK);
    sheets.paragraph(&report.subtitle, SMALL, false, MUTED);
    sheets.y += 2.0;
    sheets.rule(sheets.y);
    sheets.y += 4.0;

    for block in &report.blocks {
        match block {
            Block::Heading(text) => {
                // A heading goes with what follows it.
                sheets.room(line_height(12.0) + 3.0 * ROW);
                sheets.y += 2.0;
                sheets.paragraph(text, 12.0, true, INK);
                sheets.y += 1.0;
            }
            Block::Paragraph(text) => {
                sheets.paragraph(text, BODY, false, INK);
                sheets.y += 2.0;
            }
            Block::Note(text) => {
                sheets.paragraph(text, SMALL, false, MUTED);
                sheets.y += 1.0;
            }
            Block::Figures(items) => sheets.figures(items),
            Block::Table { columns, rows } => sheets.table(columns, rows),
            Block::Bars(items) => sheets.bars(items),
            Block::Rule => {
                sheets.room(5.0);
                sheets.y += 2.0;
                sheets.rule(sheets.y);
                sheets.y += 3.0;
            }
            Block::Picture { source, height } => sheets.picture(source, *height, &report.pictures),
        }
    }
    sheets.turn();

    let count = sheets.done.len();
    for (i, page) in sheets.done.iter_mut().enumerate() {
        let number = format!("Page {} / {count}", i + 1);
        let x = page.width - MARGIN - text_width(&number, SMALL, false);
        page.shapes.push(Shape::Text { x, y: page.height - MARGIN, text: number, size: SMALL, bold: false, color: MUTED });
    }
    sheets.done
}

/// The report as a PDF file.
pub fn pdf(report: &Report) -> Vec<u8> {
    pdf::write(&pages(report), &report.pictures, &printable(&report.title))
}

/// A text written in markdown as the blocks of a report: headings, lists, paragraphs. Marks of
/// emphasis are dropped; a link keeps its address when it leads to the web.
pub fn from_markdown(markdown: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut paragraph: Vec<String> = Vec::new();
    let flush = |paragraph: &mut Vec<String>, blocks: &mut Vec<Block>| {
        if !paragraph.is_empty() {
            blocks.push(Block::Paragraph(paragraph.join("\n")));
            paragraph.clear();
        }
    };
    for line in markdown.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            flush(&mut paragraph, &mut blocks);
        } else if trimmed.starts_with('#') {
            flush(&mut paragraph, &mut blocks);
            blocks.push(Block::Heading(unmarked(trimmed.trim_start_matches('#').trim())));
        } else if matches!(trimmed, "---" | "***" | "___") {
            flush(&mut paragraph, &mut blocks);
            blocks.push(Block::Rule);
        } else if let Some(item) = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")) {
            paragraph.push(format!("• {}", unmarked(item)));
        } else if trimmed.chars().all(|c| matches!(c, '|' | '-' | ':' | ' ')) {
            // The line under a table's headings says nothing on paper.
        } else {
            paragraph.push(unmarked(trimmed.trim_start_matches("> ")));
        }
    }
    flush(&mut paragraph, &mut blocks);
    blocks
}

fn unmarked(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        let (before, after) = rest.split_at(open);
        out.push_str(before);
        let link = after[1..].split_once("](").and_then(|(label, tail)| tail.split_once(')').map(|(url, tail)| (label, url, tail)));
        match link {
            Some((label, url, tail)) => {
                out.push_str(label);
                if url.starts_with("https://") || url.starts_with("http://") {
                    out.push_str(&format!(" ({url})"));
                }
                rest = tail;
            }
            None => {
                out.push('[');
                rest = &after[1..];
            }
        }
    }
    out.push_str(rest);
    out.replace("**", "").replace("__", "").replace('`', "")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(blocks: Vec<Block>) -> Report {
        Report { title: "Payeurs".into(), subtitle: "Garage Dupont".into(), blocks, pictures: Pictures::new() }
    }

    fn texts(page: &PageDrawing) -> Vec<&str> {
        page.shapes.iter().filter_map(|s| if let Shape::Text { text, .. } = s { Some(text.as_str()) } else { None }).collect()
    }

    fn inside(page: &PageDrawing) -> bool {
        page.shapes.iter().all(|shape| match shape {
            Shape::Text { x, y, text, size, bold, .. } => *x >= 0.0 && *y >= 0.0 && x + text_width(text, *size, *bold) <= page.width && *y < page.height,
            Shape::Rect { x, y, w, h, .. } => *x >= 0.0 && x + w <= page.width + 0.01 && y + h <= page.height,
            _ => true,
        })
    }

    #[test]
    fn a_long_table_goes_over_several_sheets_with_its_headings_on_each() {
        let columns = vec![
            Column { label: "Client".into(), right: false, width: None },
            Column { label: "Total".into(), right: true, width: Some(30.0) },
        ];
        let rows = (1..=120).map(|i| vec![format!("Client {i}"), format!("{i} €")]).collect();
        let pages = pages(&report(vec![Block::Table { columns, rows }]));
        assert!(pages.len() >= 3, "{}", pages.len());
        for (i, page) in pages.iter().enumerate() {
            let texts = texts(page);
            assert!(texts.contains(&"Client") && texts.contains(&"Total"), "headings on sheet {i}");
            assert!(texts.contains(&format!("Page {} / {}", i + 1, pages.len()).as_str()));
            assert!(inside(page), "sheet {i}");
        }
        let all: Vec<&str> = pages.iter().flat_map(texts).collect();
        assert!(all.contains(&"Client 1") && all.contains(&"Client 120"), "no row is lost");
        assert_eq!(all.iter().filter(|t| t.starts_with("Client ")).count(), 120);
    }

    #[test]
    fn many_columns_turn_the_sheet_and_long_values_are_cut() {
        let columns: Vec<Column> = (0..9).map(|i| Column { label: format!("Colonne {i}"), right: false, width: None }).collect();
        let rows = vec![(0..9).map(|_| "une valeur beaucoup trop longue pour sa colonne".to_string()).collect()];
        let pages = pages(&report(vec![Block::Table { columns, rows }]));
        assert_eq!((pages[0].width, pages[0].height), (297.0, 210.0));
        assert!(inside(&pages[0]));
        assert!(texts(&pages[0]).iter().any(|t| t.ends_with('…')));
    }

    #[test]
    fn every_kind_of_block_is_written_and_the_file_is_a_pdf() {
        let blocks = vec![
            Block::Heading("Novembre".into()),
            Block::Paragraph("Total → 3 100 € 🚀".into()),
            Block::Note("Paiements".into()),
            Block::Figures((0..5).map(|i| (format!("Indicateur {i}"), "12".to_string())).collect()),
            Block::Bars(vec![("Carte".into(), 30.0, "30 €".into()), ("Espèces".into(), -10.0, "-10 €".into())]),
            Block::Rule,
            Block::Picture { source: "absente".into(), height: 30.0 },
        ];
        let report = report(blocks);
        let drawn = pages(&report);
        assert!(texts(&drawn[0]).contains(&"Total -> 3 100 € "), "{:?}", texts(&drawn[0]));
        assert!(inside(&drawn[0]));
        assert!(pdf(&report).starts_with(b"%PDF-"));
    }

    #[test]
    fn markdown_reads_as_paper() {
        assert_eq!(
            from_markdown("# Relance\n\nBonjour **Madame**,\nvoir [les ventes](#/sales) et [le site](https://exemple.fr).\n\n- une facture\n- `FA-1`\n\n---"),
            [
                Block::Heading("Relance".into()),
                Block::Paragraph("Bonjour Madame,\nvoir les ventes et le site (https://exemple.fr).".into()),
                Block::Paragraph("• une facture\n• FA-1".into()),
                Block::Rule,
            ]
        );
    }
}
