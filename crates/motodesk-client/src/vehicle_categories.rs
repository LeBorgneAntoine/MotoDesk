//! The categories vehicles are sorted into. The service holds the list and its rules.

use serde::Deserialize;

use crate::error::ApiResult;
use crate::session::Client as Api;

/// The icons a category can carry, by the names the service knows.
pub const ICONS: &[(&str, &str)] = &[
    ("motorbike", "Moto"),
    ("scooter", "Scooter"),
    ("bike", "Vélo"),
    ("car", "Voiture"),
    ("truck", "Camion"),
    ("truck-electric", "Utilitaire électrique"),
    ("bus", "Bus"),
    ("caravan", "Caravane"),
    ("tractor", "Tracteur"),
    ("electric", "Électrique"),
    ("plug", "Rechargeable"),
    ("wheel", "Roue"),
];

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct VehicleCategory {
    /// What a vehicle holds. It never changes, whatever the category is renamed to.
    pub key: String,
    pub label: String,
    pub icon: String,
    /// Vehicles and products sorted into it: while there are some, it cannot be removed.
    #[serde(default)]
    pub used: i64,
}

/// What a shop starts with, and what the screens show until the list is read.
pub fn defaults() -> Vec<VehicleCategory> {
    [("moto", "Moto", "motorbike"), ("bicycle", "Vélo", "bike"), ("electric", "Électrique", "electric")]
        .into_iter()
        .map(|(key, label, icon)| VehicleCategory { key: key.into(), label: label.into(), icon: icon.into(), used: 0 })
        .collect()
}

pub async fn list(api: &Api) -> ApiResult<Vec<VehicleCategory>> {
    api.get("/api/vehicle-categories").await
}

/// Each write answers with the list as it now stands.
pub async fn create(api: &Api, label: &str, icon: &str) -> ApiResult<Vec<VehicleCategory>> {
    api.post("/api/vehicle-categories", &serde_json::json!({ "label": label, "icon": icon })).await
}

pub async fn update(api: &Api, key: &str, label: &str, icon: &str) -> ApiResult<Vec<VehicleCategory>> {
    api.patch(format!("/api/vehicle-categories/{key}"), &serde_json::json!({ "label": label, "icon": icon })).await
}

pub async fn delete(api: &Api, key: &str) -> ApiResult<()> {
    api.delete(format!("/api/vehicle-categories/{key}")).await
}
