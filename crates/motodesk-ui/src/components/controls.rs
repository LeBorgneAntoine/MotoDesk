//! Form controls other than text: icon button, checkbox, switch, select, tabs, and the label
//! that goes around a field.

use std::rc::Rc;

use gpui_kit::base::Button as BaseButton;
use gpui_kit::component::IndexPath;
use gpui_kit::component::checkbox::Checkbox as KitCheckbox;
use gpui_kit::component::searchable_list::{SearchableListDelegate, SearchableListItem};
use gpui_kit::component::select::{Select as KitSelect, SelectEvent, SelectState};
use gpui_kit::component::switch::Switch as KitSwitch;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, ClickEvent, Context, CursorStyle, ElementId, Entity, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement, Pixels, RenderOnce, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, div, px, rgb, transparent_black,
};

use crate::components::icon::{Icon, IconName, IconSize};
use crate::components::text_field::{Input, TextModel};
use crate::components::tooltip::tooltip;
use crate::style::{StyleExt as _, col, row, with_focus_mark};
use crate::theme::{Themed, parse_hex};

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;
type ToggleHandler = Rc<dyn Fn(bool, &mut Window, &mut App)>;
type PickHandler = Rc<dyn Fn(&SharedString, &mut Window, &mut App)>;
type ColorHandler = Rc<dyn Fn(&str, &mut Window, &mut App)>;

// ---- IconButton -----------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum IconButtonSize {
    /// 18px: inside a field or a tag.
    Xs,
    /// 24px: rows and panel headers.
    #[default]
    Sm,
    /// 28px.
    Md,
    /// Same height as a text field.
    Lg,
}

/// A button that is only an icon. Always give it a `title`: it is its tooltip and its name
/// for a screen reader.
#[derive(IntoElement)]
pub struct IconButton {
    id: ElementId,
    icon: IconName,
    title: Option<SharedString>,
    size: IconButtonSize,
    danger: bool,
    active: bool,
    disabled: bool,
    on_click: Option<ClickHandler>,
}

impl IconButton {
    pub fn new(id: impl Into<ElementId>, icon: IconName) -> Self {
        Self {
            id: id.into(),
            icon,
            title: None,
            size: IconButtonSize::default(),
            danger: false,
            active: false,
            disabled: false,
            on_click: None,
        }
    }

    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn size(mut self, size: IconButtonSize) -> Self {
        self.size = size;
        self
    }

    /// Turns red under the pointer: delete, remove.
    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    /// A toggle that is on.
    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_click(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for IconButton {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.ui();
        let (c, m) = (theme.colors, theme.m);
        let (side, icon_size) = match self.size {
            IconButtonSize::Xs => (px(18.), IconSize::Sm),
            IconButtonSize::Sm => (px(24.), IconSize::Md),
            IconButtonSize::Md => (m.control_h_md, IconSize::Md),
            IconButtonSize::Lg => (m.control_h_lg, IconSize::Md),
        };
        let (hover_bg, hover_ink) = if self.danger { (c.danger_soft, c.danger) } else { (c.bg_hover, c.text) };
        let on_click = self.on_click;

        BaseButton::new(self.id)
            .disabled(self.disabled)
            .flex_none()
            .size(side)
            .border_1()
            .border_color(transparent_black())
            .text_color(if self.active { c.accent } else { c.text_muted })
            .when(self.active, |this| this.bg(c.bg_selected))
            .cursor(if self.disabled { CursorStyle::OperationNotAllowed } else { CursorStyle::PointingHand })
            .hover(|s| s.bg(hover_bg).text_color(hover_ink))
            .active(|s| s.bg(if self.danger { c.danger_soft } else { c.bg_active }))
            .focus_visible(|s| s.border_color(c.focus_ring))
            .styles(|styles| styles.disabled(|s| s.text_color(c.text_disabled)))
            .when_some(self.title.clone(), |this, title| this.accessibility_label(title))
            .child(Icon::new(self.icon).size(icon_size))
            .when_some(self.title, |this, title| this.tooltip(tooltip(title)))
            .when_some(on_click, |this, handler| this.on_click(move |event, window, cx| handler(event, window, cx)))
    }
}

// ---- FormField ------------------------------------------------------------------------------

/// A label above a control, with a hint or an error under it. The child is the control.
#[derive(IntoElement)]
pub struct FormField {
    label: SharedString,
    required: bool,
    hint: Option<SharedString>,
    error: Option<SharedString>,
    children: Vec<AnyElement>,
}

impl FormField {
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self { label: label.into(), required: false, hint: None, error: None, children: Vec::new() }
    }

    /// Marks the label with a red asterisk.
    pub fn required(mut self) -> Self {
        self.required = true;
        self
    }

    pub fn hint(mut self, hint: impl Into<SharedString>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    /// Replaces the hint while the value is refused.
    pub fn error(mut self, error: Option<impl Into<SharedString>>) -> Self {
        self.error = error.map(Into::into);
        self
    }
}

impl ParentElement for FormField {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for FormField {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.ui();
        let (c, m) = (theme.colors, theme.m);
        col()
            .w_full()
            .gap(m.space_2)
            .child(
                row()
                    .gap(px(2.))
                    .fs_tight(m.fs_sm)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(c.text)
                    .child(self.label)
                    .when(self.required, |this| this.child(div().text_color(c.danger).child("*"))),
            )
            .children(self.children)
            .map(|this| match (self.error, self.hint) {
                (Some(error), _) => this.child(div().fs(m.fs_xs).text_color(c.danger).child(error)),
                (None, Some(hint)) => this.child(div().fs(m.fs_xs).text_color(c.text_subtle).child(hint)),
                (None, None) => this,
            })
    }
}

// ---- Checkbox and Switch --------------------------------------------------------------------

/// A box to tick. Stateless: the owner holds `checked` and changes it in `on_change`.
#[derive(IntoElement)]
pub struct Checkbox {
    id: ElementId,
    checked: bool,
    label: Option<SharedString>,
    hint: Option<SharedString>,
    disabled: bool,
    on_change: Option<ToggleHandler>,
}

impl Checkbox {
    pub fn new(id: impl Into<ElementId>, checked: bool) -> Self {
        Self { id: id.into(), checked, label: None, hint: None, disabled: false, on_change: None }
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// A line under the label saying what ticking the box does.
    pub fn hint(mut self, hint: impl Into<SharedString>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_change(mut self, handler: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for Checkbox {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        use gpui_kit::component::Disableable as _;
        let theme = cx.ui();
        let (c, m) = (theme.colors, theme.m);
        let on_change = self.on_change;
        let boxed = KitCheckbox::new(self.id)
            .checked(self.checked)
            .disabled(self.disabled)
            .when_some(self.label, |this, label| this.label(label))
            .when_some(on_change, |this, handler| this.on_click(move |checked, window, cx| handler(*checked, window, cx)));
        col().gap(px(2.)).child(boxed).when_some(self.hint, |this, hint| {
            // Aligned with the label, past the box.
            this.child(div().pl(m.space_6).fs(m.fs_xs).text_color(c.text_subtle).child(hint))
        })
    }
}

/// On or off, applied at once. Stateless, like [`Checkbox`].
#[derive(IntoElement)]
pub struct Switch {
    id: ElementId,
    checked: bool,
    label: Option<SharedString>,
    hint: Option<SharedString>,
    disabled: bool,
    on_change: Option<ToggleHandler>,
}

impl Switch {
    pub fn new(id: impl Into<ElementId>, checked: bool) -> Self {
        Self { id: id.into(), checked, label: None, hint: None, disabled: false, on_change: None }
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// A few lines under the switch saying what turning it on does.
    pub fn hint(mut self, hint: impl Into<SharedString>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_change(mut self, handler: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for Switch {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        use gpui_kit::component::Disableable as _;
        let theme = cx.ui();
        let (c, m) = (theme.colors, theme.m);
        let on_change = self.on_change;
        let switch = KitSwitch::new(self.id)
            .checked(self.checked)
            .color(c.accent)
            .disabled(self.disabled)
            .when_some(self.label, |this, label| this.label(label))
            .when_some(on_change, |this, handler| this.on_click(move |checked, window, cx| handler(*checked, window, cx)));
        col().min_w_0().gap(m.space_1).child(row().child(switch)).when_some(self.hint, |this, hint| {
            this.child(div().fs(m.fs_xs).text_color(c.text_muted).child(hint))
        })
    }
}

// ---- ColorField -----------------------------------------------------------------------------

/// A colour written `#rrggbb`, with swatches to pick from. It draws the [`TextModel`] that
/// holds the text: the model's own events tell of typing, `on_pick` of a swatch chosen.
#[derive(IntoElement)]
pub struct ColorField {
    id: ElementId,
    model: TextModel,
    presets: Vec<u32>,
    disabled: bool,
    on_pick: Option<ColorHandler>,
}

impl ColorField {
    pub fn new(id: impl Into<ElementId>, model: &TextModel) -> Self {
        Self { id: id.into(), model: model.clone(), presets: Vec::new(), disabled: false, on_pick: None }
    }

    /// The colours offered as swatches, each `0xRRGGBB`.
    pub fn presets(mut self, presets: &[u32]) -> Self {
        self.presets = presets.to_vec();
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Called with the colour of the swatch chosen, as `#rrggbb`, once the field shows it.
    pub fn on_pick(mut self, handler: impl Fn(&str, &mut Window, &mut App) + 'static) -> Self {
        self.on_pick = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for ColorField {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.ui();
        let (c, m) = (theme.colors, theme.m);
        let current = parse_hex(&self.model.text(cx));
        let disabled = self.disabled;
        let side = m.control_h_md;
        // What the text reads as: empty while it is not a colour.
        let preview = div()
            .size(side)
            .flex_none()
            .border_1()
            .border_color(c.border_input)
            .when_some(current, |this, colour| this.bg(rgb(colour)));
        let swatches = self.presets.into_iter().enumerate().map(|(ix, colour)| {
            let (model, on_pick) = (self.model.clone(), self.on_pick.clone());
            let chosen = current == Some(colour);
            div()
                .id(ElementId::NamedInteger("swatch".into(), ix as u64))
                .size(side)
                .flex_none()
                .bg(rgb(colour))
                .map(|this| if chosen { this.border_2().border_color(c.text_strong) } else { this.border_1().border_color(c.border) })
                .when(!disabled, |this| {
                    this.cursor(CursorStyle::PointingHand).on_click(move |_, window, cx| {
                        let hex = format!("#{colour:06x}");
                        model.set_text(hex.clone(), window, cx);
                        if let Some(handler) = &on_pick {
                            handler(&hex, window, cx);
                        }
                    })
                })
        });
        row()
            .id(self.id)
            .gap(m.space_2)
            .when(disabled, |this| this.opacity(0.6))
            .child(preview)
            .child(div().w(px(110.)).flex_none().child(Input::new(&self.model).mono().invalid(current.is_none()).disabled(disabled)))
            .children(swatches)
    }
}

// ---- Select ---------------------------------------------------------------------------------

/// One choice of a [`Select`]: the value the code reads, the label the user sees.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectOption {
    pub value: SharedString,
    pub label: SharedString,
    /// What tells two options apart (a reference, a brand): shown after the label, and searched.
    pub detail: Option<SharedString>,
}

impl SelectOption {
    pub fn new(value: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self { value: value.into(), label: label.into(), detail: None }
    }

    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        let detail: SharedString = detail.into();
        self.detail = (!detail.trim().is_empty()).then_some(detail);
        self
    }

    /// Whether every word typed is somewhere in the label or the detail, in any order, whatever
    /// the case and the accents: "etrier av" finds "Étrier de frein AVANT".
    fn answers(&self, query: &str) -> bool {
        let text = fold(&format!("{} {}", self.label, self.detail.as_deref().unwrap_or_default()));
        fold(query).split_whitespace().all(|word| text.contains(word))
    }
}

/// Lower case, without the accents French writes: what a search compares.
fn fold(text: &str) -> String {
    let mut folded = String::with_capacity(text.len());
    for c in text.chars().flat_map(char::to_lowercase) {
        match c {
            'à' | 'â' | 'ä' => folded.push('a'),
            'é' | 'è' | 'ê' | 'ë' => folded.push('e'),
            'î' | 'ï' => folded.push('i'),
            'ô' | 'ö' => folded.push('o'),
            'ù' | 'û' | 'ü' => folded.push('u'),
            'ç' => folded.push('c'),
            'ÿ' => folded.push('y'),
            'œ' => folded.push_str("oe"),
            'æ' => folded.push_str("ae"),
            // An accent typed or imported as its own character.
            '\u{300}'..='\u{36f}' => {}
            other => folded.push(other),
        }
    }
    folded
}

impl SearchableListItem for SelectOption {
    type Value = SharedString;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &Self::Value {
        &self.value
    }

    fn render(&self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.ui();
        let (c, m) = (theme.colors, theme.m);
        // One line, whatever there is to say: the rows of the list share one height.
        row()
            .w_full()
            .min_w_0()
            .gap(m.space_2)
            .child(div().flex_1().min_w_0().one_line().child(self.label.clone()))
            .when_some(self.detail.clone(), |this, detail| {
                this.child(div().max_w(px(130.)).one_line().fs(m.fs_xs).text_color(c.text_muted).child(detail))
            })
    }
}

/// The options of one select: all of them, shared between the selects that offer the same ones,
/// and which of them answer what is typed in its search box.
struct SelectOptions {
    all: Rc<Vec<SelectOption>>,
    /// `None` while nothing is searched: every option, and no list of them to keep.
    matched: Option<Vec<usize>>,
}

impl SelectOptions {
    fn new(all: Rc<Vec<SelectOption>>) -> Self {
        Self { all, matched: None }
    }

    fn search(&mut self, query: &str) {
        self.matched = (!query.trim().is_empty())
            .then(|| self.all.iter().enumerate().filter(|(_, option)| option.answers(query)).map(|(ix, _)| ix).collect());
    }

    fn count(&self) -> usize {
        self.matched.as_ref().map_or(self.all.len(), Vec::len)
    }

    fn shown(&self, row: usize) -> Option<&SelectOption> {
        let ix = match &self.matched {
            Some(matched) => *matched.get(row)?,
            None => row,
        };
        self.all.get(ix)
    }
}

impl SearchableListDelegate for SelectOptions {
    type Item = SelectOption;

    fn items_count(&self, _: usize) -> usize {
        self.count()
    }

    fn item(&self, ix: IndexPath) -> Option<&SelectOption> {
        self.shown(ix.row)
    }

    fn position<V>(&self, value: &V) -> Option<IndexPath>
    where
        SelectOption: SearchableListItem<Value = V>,
        V: PartialEq,
    {
        (0..self.count())
            .find(|row| self.shown(*row).is_some_and(|option| SearchableListItem::value(option) == value))
            .map(IndexPath::new)
    }

    fn perform_search(&mut self, query: &str, _: &mut Window, _: &mut App) -> Task<()> {
        self.search(query);
        Task::ready(())
    }
}

/// The choice of one [`Select`], owned by the view that reads it. Clones share the choice.
#[derive(Clone)]
pub struct SelectModel {
    state: Entity<SelectState<SelectOptions>>,
    searchable: bool,
}

impl SelectModel {
    /// `selected` is the value to start on, when it is one of the options.
    pub fn new(options: Vec<SelectOption>, selected: Option<&str>, window: &mut Window, cx: &mut App) -> Self {
        Self::build(Rc::new(options), selected, false, window, cx)
    }

    /// Too many options to scroll through (a catalogue): the list that opens has a search box.
    /// The options are shared, so that several selects can offer the same thousands.
    pub fn searchable(options: Rc<Vec<SelectOption>>, selected: Option<&str>, window: &mut Window, cx: &mut App) -> Self {
        Self::build(options, selected, true, window, cx)
    }

    fn build(options: Rc<Vec<SelectOption>>, selected: Option<&str>, searchable: bool, window: &mut Window, cx: &mut App) -> Self {
        let index = selected.and_then(|value| options.iter().position(|o| o.value.as_ref() == value)).map(IndexPath::new);
        let state = cx.new(|cx| SelectState::new(SelectOptions::new(options), index, window, cx).searchable(searchable));
        Self { state, searchable }
    }

    /// The chosen value, or `None` when nothing is chosen yet.
    pub fn value(&self, cx: &App) -> Option<String> {
        self.state.read(cx).selected_value().map(|v| v.to_string())
    }

    pub fn set_value(&self, value: &str, window: &mut Window, cx: &mut App) {
        let value = SharedString::from(value.to_string());
        self.state.update(cx, |state, cx| state.set_selected_value(&value, window, cx));
    }

    /// Call `handler` on the owning view when the user picks another option.
    pub fn on_change<V: 'static>(
        &self,
        window: &mut Window,
        cx: &mut Context<V>,
        handler: impl Fn(&mut V, Option<String>, &mut Window, &mut Context<V>) + 'static,
    ) -> Subscription {
        cx.subscribe_in(&self.state, window, move |view, _, event: &SelectEvent<SelectOptions>, window, cx| {
            let SelectEvent::Confirm(value) = event;
            handler(view, value.as_ref().map(|v| v.to_string()), window, cx)
        })
    }
}

/// A dropdown over a fixed list of options.
#[derive(IntoElement)]
pub struct Select {
    model: SelectModel,
    placeholder: Option<SharedString>,
    disabled: bool,
    menu_width: Option<Pixels>,
}

impl Select {
    pub fn new(model: &SelectModel) -> Self {
        Self { model: model.clone(), placeholder: None, disabled: false, menu_width: None }
    }

    /// The width of the list that opens, when the field is too narrow to read its options
    /// (a column of a line editor). Without it the list is as wide as the field.
    pub fn menu_width(mut self, width: Pixels) -> Self {
        self.menu_width = Some(width);
        self
    }

    pub fn placeholder(mut self, text: impl Into<SharedString>) -> Self {
        self.placeholder = Some(text.into());
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl RenderOnce for Select {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        use gpui_kit::Focusable as _;
        let theme = cx.ui();
        let (c, m) = (theme.colors, theme.m);
        let focused = !self.disabled && self.model.state.read(cx).focus_handle(cx).contains_focused(window, cx);
        let field = KitSelect::new(&self.model.state)
            .h(m.control_h_lg)
            .disabled(self.disabled)
            .when_some(self.menu_width, |this, width| this.menu_width(width))
            .when_some(self.placeholder, |this, text| this.placeholder(text))
            .when(self.model.searchable, |this| this.search_placeholder("Rechercher…"));
        div().w_full().text_size(m.fs_md).child(with_focus_mark(field, focused, c.border_focus))
    }
}

// ---- SearchField ----------------------------------------------------------------------------

/// The search box of a list: a magnifier, the text, a cross to empty it.
#[derive(IntoElement)]
pub struct SearchField {
    model: TextModel,
    width: Option<Pixels>,
    tall: bool,
}

impl SearchField {
    pub fn new(model: &TextModel) -> Self {
        Self { model: model.clone(), width: None, tall: false }
    }

    pub fn width(mut self, width: Pixels) -> Self {
        self.width = Some(width);
        self
    }

    /// The till's search box.
    pub fn tall(mut self) -> Self {
        self.tall = true;
        self
    }
}

impl RenderOnce for SearchField {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let input = Input::new(&self.model).icon(IconName::Search).clearable();
        div()
            .flex_none()
            .map(|this| match self.width {
                Some(width) => this.w(width),
                None => this.w(px(280.)),
            })
            .child(if self.tall { input.tall() } else { input })
    }
}

// ---- Tabs -----------------------------------------------------------------------------------

/// One tab: a stable id, a label, and optionally an icon and a count.
#[derive(Debug, Clone, PartialEq)]
pub struct TabItem {
    pub id: SharedString,
    pub label: SharedString,
    pub icon: Option<IconName>,
    pub badge: Option<SharedString>,
}

impl TabItem {
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self { id: id.into(), label: label.into(), icon: None, badge: None }
    }

    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn badge(mut self, badge: impl Into<SharedString>) -> Self {
        self.badge = Some(badge.into());
        self
    }
}

/// A row of tabs over the content they switch. Stateless: the owner holds the active id.
#[derive(IntoElement)]
pub struct Tabs {
    id: ElementId,
    items: Vec<TabItem>,
    active: SharedString,
    small: bool,
    on_change: Option<PickHandler>,
}

impl Tabs {
    pub fn new(id: impl Into<ElementId>, items: Vec<TabItem>, active: impl Into<SharedString>) -> Self {
        Self { id: id.into(), items, active: active.into(), small: false, on_change: None }
    }

    pub fn small(mut self) -> Self {
        self.small = true;
        self
    }

    pub fn on_change(mut self, handler: impl Fn(&SharedString, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for Tabs {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.ui();
        let (c, m) = (theme.colors, theme.m);
        let (height, pad, font) =
            if self.small { (px(30.), m.space_2, m.fs_sm) } else { (px(36.), m.space_3, m.fs_md) };
        let on_change = self.on_change;

        row().id(self.id).w_full().gap(m.space_1).hairline_bottom(c.border).children(self.items.into_iter().map(
            |item| {
                let active = item.id == self.active;
                let on_change = on_change.clone();
                let id = item.id.clone();
                BaseButton::new(ElementId::Name(item.id.clone()))
                    .flex_none()
                    .h(height)
                    .px(pad)
                    .gap(m.space_2)
                    .border_b_2()
                    .border_color(if active { c.accent } else { transparent_black() })
                    .text_color(if active { c.accent } else { c.text_muted })
                    .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                    .fs_tight(font)
                    .cursor(CursorStyle::PointingHand)
                    .selected(active)
                    .hover(|s| if active { s } else { s.bg(c.bg_hover).text_color(c.text) })
                    .when_some(item.icon, |this, icon| this.child(Icon::new(icon)))
                    .child(item.label)
                    .when_some(item.badge, |this, badge| {
                        this.child(
                            row()
                                .justify_center()
                                .min_w(px(18.))
                                .h(px(18.))
                                .px(px(5.))
                                .bg(if active { c.accent_soft } else { c.bg_app })
                                .text_color(if active { c.accent } else { c.text_muted })
                                .text_size(m.fs_xs)
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(badge),
                        )
                    })
                    .when_some(on_change, |this, handler| this.on_click(move |_, window, cx| handler(&id, window, cx)))
            },
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalogue() -> SelectOptions {
        SelectOptions::new(Rc::new(vec![
            SelectOption::new("-", "Ligne libre"),
            SelectOption::new("p1", "Étrier de frein AVANT").detail("BR-100 · Brembo"),
            SelectOption::new("p2", "Plaquettes de frein arrière").detail("EBC-12 · EBC"),
        ]))
    }

    fn found(options: &mut SelectOptions, query: &str) -> Vec<String> {
        options.search(query);
        (0..options.count()).map(|row| options.shown(row).unwrap().value.to_string()).collect()
    }

    #[test]
    fn a_search_finds_words_in_any_order_without_minding_case_or_accents() {
        let mut options = catalogue();
        assert_eq!(found(&mut options, "etrier avant"), ["p1"]);
        assert_eq!(found(&mut options, "ARRIERE plaquettes"), ["p2"]);
        assert_eq!(found(&mut options, "frein"), ["p1", "p2"]);
        assert!(found(&mut options, "frein pneu").is_empty());
        assert_eq!(found(&mut options, "  "), ["-", "p1", "p2"], "nothing typed: everything");
    }

    #[test]
    fn a_search_reads_the_reference_and_the_brand() {
        let mut options = catalogue();
        assert_eq!(found(&mut options, "br-100"), ["p1"]);
        assert_eq!(found(&mut options, "brembo"), ["p1"]);
    }

    #[test]
    fn an_accent_written_as_its_own_character_is_ignored_too() {
        assert_eq!(fold("E\u{301}trier Œil Ça"), "etrier oeil ca");
    }
}
