//! The categories vehicles are sorted into, read once for every screen that names or draws them.

use motodesk_client::vehicle_categories::{self as api, VehicleCategory};
use motodesk_ui::gpui::{App, AppContext as _, Context, Entity, Global};
use motodesk_ui::{IconChoice, IconName, VEHICLE_ICON};

use crate::backend::ApiExt as _;

pub struct VehicleCategories {
    pub list: Vec<VehicleCategory>,
}

struct GlobalCategories(Entity<VehicleCategories>);

impl Global for GlobalCategories {}

impl VehicleCategories {
    pub fn init(cx: &mut App) {
        let state = cx.new(|_| VehicleCategories { list: api::defaults() });
        cx.set_global(GlobalCategories(state));
    }

    pub fn global(cx: &App) -> Entity<VehicleCategories> {
        cx.global::<GlobalCategories>().0.clone()
    }

    /// Read the list again: another PC may have changed it. What is held stays if it cannot be.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        cx.api(
            |client| async move { api::list(&client).await },
            |this, result, cx| {
                if let Ok(list) = result {
                    this.set(list, cx);
                }
            },
        );
    }

    pub fn set(&mut self, list: Vec<VehicleCategory>, cx: &mut Context<Self>) {
        if self.list != list {
            self.list = list;
            cx.notify();
        }
    }
}

/// Ask for the list again: a screen that shows categories does so when it is opened.
pub fn refresh(cx: &mut App) {
    VehicleCategories::global(cx).update(cx, |categories, cx| categories.refresh(cx));
}

pub fn all(cx: &App) -> Vec<VehicleCategory> {
    VehicleCategories::global(cx).read(cx).list.clone()
}

/// What a category is called. One this PC does not know yet shows its key.
pub fn label(key: &str, cx: &App) -> String {
    let categories = VehicleCategories::global(cx);
    let found = categories.read(cx).list.iter().find(|category| category.key == key).map(|category| category.label.clone());
    found.unwrap_or_else(|| key.to_string())
}

pub fn icon(key: &str, cx: &App) -> IconName {
    let categories = VehicleCategories::global(cx);
    let found = categories.read(cx).list.iter().find(|category| category.key == key).map(|category| drawn(&category.icon));
    found.unwrap_or(VEHICLE_ICON)
}

/// The drawing of an icon the service knows by name.
pub fn drawn(name: &str) -> IconName {
    match name {
        "motorbike" => IconName::Motorbike,
        "scooter" => IconName::Scooter,
        "bike" => IconName::Bike,
        // Not `IconName::Car`: the kit draws its wheel under that name.
        "car" => IconName::CarFront,
        "truck" => IconName::Truck,
        "truck-electric" => IconName::TruckElectric,
        "bus" => IconName::BusFront,
        "caravan" => IconName::Caravan,
        "tractor" => IconName::Tractor,
        "electric" => IconName::Zap,
        "plug" => IconName::PlugZap,
        _ => VEHICLE_ICON,
    }
}

/// Every icon a category can carry, as the edit form offers them.
pub fn icon_choices() -> Vec<IconChoice> {
    api::ICONS.iter().map(|(name, title)| IconChoice::new(*name, drawn(name), *title)).collect()
}

#[cfg(test)]
mod tests {
    // Not `super::*`: it would bring in GPUI's own `test` attribute in place of Rust's.
    use motodesk_client::vehicle_categories::ICONS;
    use motodesk_ui::VEHICLE_ICON;

    use super::drawn;

    #[test]
    fn every_icon_on_offer_has_its_own_drawing() {
        for (name, _) in ICONS {
            assert_eq!(drawn(name) == VEHICLE_ICON, *name == "wheel", "{name}");
        }
        let mut seen = Vec::new();
        for (name, _) in ICONS {
            assert!(!seen.contains(&drawn(name)), "{name} is drawn like another");
            seen.push(drawn(name));
        }
    }
}
