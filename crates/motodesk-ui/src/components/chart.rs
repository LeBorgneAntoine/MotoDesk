//! Charts of one series: bars, a line, or a ring. Colours come from the theme; bars are square.

use gpui_kit::component::chart::{BarChart, LineChart, PieChart};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, ElementId, Hsla, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, Window, div, px,
};

use crate::style::{StyleExt as _, col, row};
use crate::theme::Themed;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChartKind {
    Bar,
    Line,
    /// Shares of a whole, with its legend. Values below zero are left out.
    Donut,
}

/// One point: its name, its value, and the value as it is read.
#[derive(Clone)]
pub struct ChartPoint {
    pub label: SharedString,
    pub value: f64,
    pub shown: SharedString,
}

impl ChartPoint {
    pub fn new(label: impl Into<SharedString>, value: f64, shown: impl Into<SharedString>) -> Self {
        Self { label: label.into(), value, shown: shown.into() }
    }
}

#[derive(IntoElement)]
pub struct Chart {
    id: ElementId,
    kind: ChartKind,
    points: Vec<ChartPoint>,
}

impl Chart {
    pub fn new(id: impl Into<ElementId>, kind: ChartKind, points: Vec<ChartPoint>) -> Self {
        Self { id: id.into(), kind, points }
    }
}

const HEIGHT: f32 = 240.;
/// How many names an axis can write under its marks.
const NAMES: usize = 12;

impl RenderOnce for Chart {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.ui();
        let (c, m) = (theme.colors, theme.m);
        let every = self.points.len().div_ceil(NAMES).max(1);
        match self.kind {
            ChartKind::Bar => {
                let accent = c.accent;
                div().w_full().h(px(HEIGHT)).fs(m.fs_xs).child(
                    BarChart::new(self.points)
                        .id(self.id)
                        .band(|point| point.label.clone())
                        .value(|point| point.value)
                        .fill(move |_, _, _, _| accent)
                        .tick_margin(every)
                        .tooltip_value(|point, _| point.shown.clone()),
                )
            }
            ChartKind::Line => div().w_full().h(px(HEIGHT)).fs(m.fs_xs).child(
                LineChart::new(self.points)
                    .id(self.id)
                    .x(|point| point.label.clone())
                    .y(|point| point.value)
                    .stroke(c.accent)
                    .linear()
                    .dot()
                    .tick_margin(every)
                    .tooltip_value(|point, _| point.shown.clone()),
            ),
            ChartKind::Donut => {
                // Six hues of the theme, then the same ones paler: enough to tell a dozen shares apart.
                let hues = [c.accent, c.success, c.warning, c.danger, c.text_muted, c.border_strong];
                let shades: [Hsla; 12] = std::array::from_fn(|i| if i < 6 { hues[i] } else { hues[i - 6].opacity(0.5) });
                let points: Vec<(usize, ChartPoint)> = self.points.into_iter().filter(|p| p.value > 0.).enumerate().collect();
                let legend = col().flex_1().min_w_0().gap(m.space_1).fs(m.fs_sm).children(points.iter().map(|(i, point)| {
                    row()
                        .gap(m.space_2)
                        .items_center()
                        .child(div().flex_none().size(px(10.)).bg(shades[i % shades.len()]))
                        .child(div().flex_1().min_w_0().one_line().child(point.label.clone()))
                        .child(div().flex_none().text_color(c.text_muted).child(point.shown.clone()))
                }));
                let empty = points.is_empty();
                row()
                    .w_full()
                    .gap(m.space_4)
                    .items_center()
                    .when(!empty, |this| {
                        this.child(
                            div().flex_none().size(px(200.)).child(
                                PieChart::new(points)
                                    .id(self.id)
                                    .value(|(_, point)| point.value as f32)
                                    .color(move |(i, _): &(usize, ChartPoint)| shades[i % shades.len()])
                                    .outer_radius(96.)
                                    .inner_radius_ratio(0.6),
                            ),
                        )
                    })
                    .child(legend)
            }
        }
    }
}
