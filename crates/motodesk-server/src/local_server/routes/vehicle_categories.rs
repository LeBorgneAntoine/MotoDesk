//! The categories vehicles are sorted into: motorbike, bicycle, scooter, whatever the shop sells.
//!
//! The list is a setting of the shop (`vehicle.categories`), so that it travels to the other PCs
//! as the settings do. A vehicle holds the key of its category, which never changes: renaming a
//! category keeps its vehicles in it. The rules (names told apart, icons from a known set, none
//! removed while in use) are here, and here only.

use axum::{
    extract::{Path, State},
    http::StatusCode,
    routing::{get, patch},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::SqlitePool;

use crate::local_server::auth_guard::AdminUser;
use crate::local_server::error::{LocalError, LocalResult};
use crate::local_server::routes::catalog;
use crate::local_server::state::SharedState;

pub const SETTING: &str = "vehicle.categories";

/// The icons a category can carry. The interface draws each of these names.
pub const ICONS: &[&str] = &[
    "motorbike", "scooter", "bike", "car", "truck", "truck-electric", "bus", "caravan", "tractor", "electric", "plug",
    "wheel",
];

const MAX_CATEGORIES: usize = 30;
const MAX_LABEL_CHARS: usize = 40;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Category {
    pub key: String,
    pub label: String,
    pub icon: String,
}

/// What a shop starts with: the three kinds of vehicle there were before the list could be edited.
pub fn defaults() -> Vec<Category> {
    [("moto", "Moto", "motorbike"), ("bicycle", "Vélo", "bike"), ("electric", "Électrique", "electric")]
        .into_iter()
        .map(|(key, label, icon)| Category { key: key.into(), label: label.into(), icon: icon.into() })
        .collect()
}

pub async fn load<'e>(db: impl sqlx::SqliteExecutor<'e>) -> LocalResult<Vec<Category>> {
    let row: Option<(String,)> = sqlx::query_as("SELECT value FROM app_settings WHERE key = $1 AND deleted_at IS NULL")
        .bind(SETTING)
        .fetch_optional(db)
        .await?;
    // A value that cannot be read must not leave the shop without categories.
    Ok(row
        .and_then(|(value,)| serde_json::from_str::<Vec<Category>>(&value).ok())
        .filter(|list| !list.is_empty())
        .unwrap_or_else(defaults))
}

/// Refuse a vehicle sorted into a category the shop does not have.
pub async fn check<'e>(db: impl sqlx::SqliteExecutor<'e>, kind: &Option<String>) -> LocalResult<()> {
    if kind.is_some() {
        for_new_vehicle(db, kind).await?;
    }
    Ok(())
}

/// The category of a new vehicle: the one asked for, refused when the shop does not have it, or
/// the shop's first when none is.
pub async fn for_new_vehicle<'e>(db: impl sqlx::SqliteExecutor<'e>, kind: &Option<String>) -> LocalResult<String> {
    let categories = load(db).await?;
    match kind.as_deref() {
        // The list read is never empty.
        None => Ok(categories[0].key.clone()),
        Some(kind) if categories.iter().any(|category| category.key == kind) => Ok(kind.to_string()),
        Some(kind) => Err(LocalError::BadRequest(format!("Type de véhicule inconnu : « {kind} »."))),
    }
}

/// The category `word` names: by its name as the shop writes it, or by its key.
pub fn find<'a>(categories: &'a [Category], word: &str) -> Option<&'a Category> {
    let word = word.trim().to_lowercase();
    categories
        .iter()
        .find(|category| category.label.to_lowercase() == word)
        .or_else(|| categories.iter().find(|category| category.key == word))
}

pub fn router() -> Router<SharedState> {
    Router::new()
        .route("/api/vehicle-categories", get(list).post(create))
        .route("/api/vehicle-categories/:key", patch(update).delete(remove))
}

/// Vehicles and products of the catalogue sorted into `key`.
async fn used_by(db: &SqlitePool, key: &str) -> LocalResult<i64> {
    let (count,): (i64,) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM vehicles WHERE vehicle_type = $1 AND deleted_at IS NULL)
              + (SELECT COUNT(*) FROM products WHERE vehicle_type = $1 AND deleted_at IS NULL)",
    )
    .bind(key)
    .fetch_one(db)
    .await?;
    Ok(count)
}

async fn listed(db: &SqlitePool) -> LocalResult<Vec<Value>> {
    let mut out = Vec::new();
    for category in load(db).await? {
        let used = used_by(db, &category.key).await?;
        out.push(json!({ "key": category.key, "label": category.label, "icon": category.icon, "used": used }));
    }
    Ok(out)
}

async fn list(State(state): State<SharedState>) -> LocalResult<Json<Vec<Value>>> {
    Ok(Json(listed(&state.db).await?))
}

#[derive(Debug, Deserialize)]
struct CategoryInput {
    label: String,
    icon: String,
}

/// The name as it is kept, once it is known to be usable beside `others`.
fn checked(input: &CategoryInput, others: &[&Category]) -> LocalResult<String> {
    let label = input.label.split_whitespace().collect::<Vec<_>>().join(" ");
    if label.is_empty() || label.chars().count() > MAX_LABEL_CHARS {
        return Err(LocalError::BadRequest(format!("Le nom de la catégorie doit faire de 1 à {MAX_LABEL_CHARS} caractères.")));
    }
    if others.iter().any(|other| other.label.to_lowercase() == label.to_lowercase()) {
        return Err(LocalError::BadRequest("Une catégorie porte déjà ce nom.".into()));
    }
    if !ICONS.contains(&input.icon.as_str()) {
        return Err(LocalError::BadRequest("Icône inconnue.".into()));
    }
    Ok(label)
}

/// Save the whole list, as a setting: an administrator's to change, announced like the others.
async fn save(state: &SharedState, list: &[Category]) -> LocalResult<()> {
    let Json(_) = catalog::settings_put_key(State(state.clone()), Path(SETTING.to_string()), Json(json!({ "value": list }))).await?;
    Ok(())
}

async fn create(
    State(state): State<SharedState>,
    _admin: AdminUser,
    Json(input): Json<CategoryInput>,
) -> LocalResult<(StatusCode, Json<Vec<Value>>)> {
    let mut categories = load(&state.db).await?;
    if categories.len() >= MAX_CATEGORIES {
        return Err(LocalError::BadRequest(format!("{MAX_CATEGORIES} catégories au plus.")));
    }
    let label = checked(&input, &categories.iter().collect::<Vec<_>>())?;
    // A readable key, that no other category has or had a vehicle under.
    let stem = catalog::slugify(&label);
    let mut key = stem.clone();
    let mut n = 2;
    while categories.iter().any(|category| category.key == key) || used_by(&state.db, &key).await? > 0 {
        key = format!("{stem}-{n}");
        n += 1;
    }
    categories.push(Category { key, label, icon: input.icon });
    save(&state, &categories).await?;
    Ok((StatusCode::CREATED, Json(listed(&state.db).await?)))
}

async fn update(
    State(state): State<SharedState>,
    _admin: AdminUser,
    Path(key): Path<String>,
    Json(input): Json<CategoryInput>,
) -> LocalResult<Json<Vec<Value>>> {
    let mut categories = load(&state.db).await?;
    let at = categories.iter().position(|category| category.key == key).ok_or(LocalError::NotFound)?;
    let others: Vec<&Category> = categories.iter().filter(|category| category.key != key).collect();
    let label = checked(&input, &others)?;
    categories[at] = Category { key, label, icon: input.icon };
    save(&state, &categories).await?;
    Ok(Json(listed(&state.db).await?))
}

async fn remove(State(state): State<SharedState>, _admin: AdminUser, Path(key): Path<String>) -> LocalResult<Json<Vec<Value>>> {
    let mut categories = load(&state.db).await?;
    let at = categories.iter().position(|category| category.key == key).ok_or(LocalError::NotFound)?;
    let used = used_by(&state.db, &key).await?;
    if used > 0 {
        return Err(LocalError::BadRequest(format!(
            "Cette catégorie est utilisée par {used} véhicule(s) ou article(s) : changez-les de catégorie d'abord."
        )));
    }
    if categories.len() == 1 {
        return Err(LocalError::BadRequest("Il faut garder au moins une catégorie.".into()));
    }
    categories.remove(at);
    save(&state, &categories).await?;
    Ok(Json(listed(&state.db).await?))
}
