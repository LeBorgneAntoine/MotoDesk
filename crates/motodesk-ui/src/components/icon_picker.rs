//! A grid of icons to choose one from: what a category is drawn with.

use std::rc::Rc;

use gpui_kit::{App, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window};

use crate::components::controls::{IconButton, IconButtonSize};
use crate::components::icon::IconName;
use crate::style::row;
use crate::theme::Themed;

type PickHandler = Rc<dyn Fn(&SharedString, &mut Window, &mut App)>;

/// One icon on offer: the value the code keeps, the drawing, and its name for whoever hovers it.
#[derive(Clone)]
pub struct IconChoice {
    pub value: SharedString,
    pub icon: IconName,
    pub title: SharedString,
}

impl IconChoice {
    pub fn new(value: impl Into<SharedString>, icon: IconName, title: impl Into<SharedString>) -> Self {
        Self { value: value.into(), icon, title: title.into() }
    }
}

#[derive(IntoElement)]
pub struct IconPicker {
    id: &'static str,
    choices: Vec<IconChoice>,
    selected: SharedString,
    on_pick: PickHandler,
}

impl IconPicker {
    pub fn new(
        id: &'static str,
        choices: Vec<IconChoice>,
        selected: impl Into<SharedString>,
        on_pick: impl Fn(&SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self { id, choices, selected: selected.into(), on_pick: Rc::new(on_pick) }
    }
}

impl RenderOnce for IconPicker {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let m = cx.ui().m;
        let (selected, on_pick, id) = (self.selected, self.on_pick, self.id);
        row().flex_wrap().gap(m.space_2).children(self.choices.into_iter().enumerate().map(move |(ix, choice)| {
            let (value, on_pick) = (choice.value.clone(), on_pick.clone());
            IconButton::new((id, ix), choice.icon)
                .title(choice.title)
                .size(IconButtonSize::Md)
                .active(choice.value == selected)
                .on_click(move |_, window, cx| on_pick(&value, window, cx))
        }))
    }
}
