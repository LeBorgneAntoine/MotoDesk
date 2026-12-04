//! What the assistant may propose to change, and how a proposal is run once a person confirms it.
//!
//! The model never writes. It names an action of this closed list and gives values; the app reads
//! the record as it is, builds the request the screens would send, and shows what would change.
//! Only [`apply`], reached by the confirm route, sends that request, through the service's own
//! routes: the same rules, the same replication. Nothing here deletes, seals, collects money, or
//! touches settings or accounts.

use axum::body::{to_bytes, Body};
use axum::http::{header, Method, Request};
use axum::Router;
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use tower::ServiceExt as _;

use super::catalog::vehicle_type_words;
use super::query::euros;
use crate::local_server::local_auth::LOCAL_TOKEN_HEADER;
use crate::local_server::routes::vehicle_categories::{self, Category};

/// The service's own routes, called as the screens call them.
#[derive(Clone)]
pub struct Api {
    pub router: Router,
    pub token: String,
}

impl Api {
    /// The answer of a route, or the reason it gives for refusing.
    pub async fn call(&self, method: Method, path: &str, body: Option<&Value>) -> Result<Value, String> {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header(LOCAL_TOKEN_HEADER, &self.token)
            .header(header::CONTENT_TYPE, "application/json")
            .body(body.map_or_else(Body::empty, |body| Body::from(body.to_string())))
            .map_err(|e| e.to_string())?;
        let response = self.router.clone().oneshot(request).await.map_err(|e| e.to_string())?;
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 4 * 1024 * 1024).await.map_err(|e| e.to_string())?;
        let value: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        if status.is_success() {
            return Ok(value);
        }
        Err(value
            .pointer("/error/message")
            .and_then(Value::as_str)
            .map_or_else(|| format!("La demande a été refusée ({status})."), str::to_string))
    }

    async fn read(&self, path: &str) -> Result<Value, String> {
        self.call(Method::GET, path, None).await
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Text,
    /// Given in euros, sent in cents.
    Money,
    /// A percentage, sent in hundredths of a percent.
    Percent,
    /// Units with decimals, sent as they are.
    Units,
    Whole,
    Date,
    Flag,
    Choice(&'static [(&'static str, &'static str)]),
    /// One of the categories the shop sorts its vehicles into.
    VehicleType,
}

struct Field {
    /// The name the model gives it.
    name: &'static str,
    /// The name the route takes and the record holds.
    key: &'static str,
    label: &'static str,
    kind: Kind,
}

const fn field(name: &'static str, label: &'static str, kind: Kind) -> Field {
    Field { name, key: name, label, kind }
}

/// A field the model gives in euros or percent, under a name that says nothing of cents.
const fn named(name: &'static str, key: &'static str, label: &'static str, kind: Kind) -> Field {
    Field { name, key, label, kind }
}

const CLIENT: &[Field] = &[
    field("is_company", "Professionnel", Kind::Flag),
    field("first_name", "Prénom", Kind::Text),
    field("last_name", "Nom", Kind::Text),
    field("contact_name", "Contact", Kind::Text),
    field("siren", "SIREN ou SIRET", Kind::Text),
    field("vat_number", "N° TVA", Kind::Text),
    field("phone", "Téléphone", Kind::Text),
    field("email", "E-mail", Kind::Text),
    field("address", "Adresse", Kind::Text),
    field("notes", "Notes", Kind::Text),
];

const VEHICLE: &[Field] = &[
    field("vehicle_type", "Type", Kind::VehicleType),
    field("make", "Marque", Kind::Text),
    field("model", "Modèle", Kind::Text),
    field("year", "Année", Kind::Whole),
    field("plate_number", "Immatriculation", Kind::Text),
    field("vin_or_serial", "N° de série", Kind::Text),
    field("odometer_value", "Compteur", Kind::Whole),
    field("notes", "Notes", Kind::Text),
];

const UNITS: &[(&str, &str)] = &[
    ("piece", "pièce"),
    ("liter", "litre"),
    ("meter", "mètre"),
    ("kg", "kg"),
    ("hour", "heure"),
    ("service", "forfait"),
];

const PRODUCT: &[Field] = &[
    field("name", "Nom", Kind::Text),
    field("sku", "Référence", Kind::Text),
    field("brand", "Marque", Kind::Text),
    field("unit", "Unité", Kind::Choice(UNITS)),
    field("is_service", "Prestation", Kind::Flag),
    named("selling_price", "selling_price_ttc_cents", "Prix de vente TTC", Kind::Money),
    named("purchase_price", "purchase_price_ht_cents", "Prix d'achat HT", Kind::Money),
    named("vat_rate", "vat_rate_bp", "TVA", Kind::Percent),
    field("low_stock_threshold", "Seuil d'alerte", Kind::Whole),
    field("is_active", "Actif", Kind::Flag),
];

const ORDER_STATUSES: &[(&str, &str)] = &[("pending", "En attente"), ("in_progress", "En cours"), ("ready", "Prêt")];

const ORDER: &[Field] = &[
    field("label", "Intitulé", Kind::Text),
    field("status", "État", Kind::Choice(ORDER_STATUSES)),
    field("promised_at", "Promis le", Kind::Date),
    field("mileage", "Kilométrage", Kind::Whole),
    field("planned_hours", "Heures prévues", Kind::Units),
    field("notes", "Notes", Kind::Text),
];

const MOVEMENTS: &[(&str, &str)] = &[("reception", "Réception"), ("adjustment", "Ajustement")];

/// What each update must send back unchanged: a route replaces the whole record.
const CLIENT_KEPT: &[&str] = &[
    "first_name", "last_name", "phone", "email", "address", "notes", "credit_limit_cents", "credit_blocked", "is_company",
    "contact_name", "siren", "vat_number",
];
const VEHICLE_KEPT: &[&str] = &[
    "vehicle_type", "make", "model", "year", "cylinder_capacity", "vin_or_serial", "plate_number", "odometer_value",
    "odometer_unit", "is_stock", "purchase_price_ht_cents", "selling_price_ttc_cents", "notes",
];
const PRODUCT_KEPT: &[&str] = &[
    "name", "category_id", "sku", "brand", "description", "unit", "is_service", "purchase_price_ht_cents",
    "selling_price_ttc_cents", "vat_rate_bp", "low_stock_threshold", "is_active", "vehicle_type", "year",
    "cylinder_capacity", "vin_or_serial", "plate_number", "odometer_value", "odometer_unit", "notes", "parent_id",
    "variant_label", "variant_attrs",
];
/// Kept by the database as 0 or 1, taken by the routes as true or false.
const FLAGS: &[&str] = &["credit_blocked", "is_company", "is_stock", "is_service", "is_active"];

/// One line of what would change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub label: String,
    /// `None` for what does not exist yet.
    pub before: Option<String>,
    pub after: String,
}

/// A record a proposal touches or made, to open it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub kind: String,
    pub id: String,
    pub label: String,
}

/// A request ready to be sent once confirmed.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Planned {
    pub method: String,
    pub path: String,
    /// What to send; for an update, only what changes.
    pub body: Value,
    /// For an update: where the record is read, and what the changed fields held when proposed.
    pub unchanged: Option<(String, Map<String, Value>)>,
    /// The fields to take from the record as it is then, for a route that replaces it whole.
    #[serde(default)]
    pub kept: Vec<String>,
    /// What the answer creates, or the record changed.
    pub record: Record,
}

/// What the person is shown, and what runs if they confirm.
#[derive(Debug, Clone)]
pub struct Proposal {
    pub id: String,
    pub action: String,
    pub title: String,
    pub changes: Vec<Change>,
    pub request: Planned,
}

/// Where a proposal points: a record of an answer, as the toolbox resolves it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub id: String,
    pub label: String,
}

/// What the model asked for, its references resolved.
#[derive(Debug, Default)]
pub struct Asked {
    pub action: String,
    pub target: Option<Target>,
    pub client: Option<Target>,
    pub vehicle: Option<Target>,
    pub fields: Map<String, Value>,
    pub lines: Vec<Line>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LineAsked {
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub quantity: Option<f64>,
    #[serde(default)]
    pub unit_price_ttc: Option<f64>,
    #[serde(default)]
    pub vat_rate: Option<f64>,
}

#[derive(Debug, Default)]
pub struct Line {
    pub product: Option<Target>,
    pub asked: LineAsked,
}

fn percent_text(bp: i64) -> String {
    let whole = bp / 100;
    if bp % 100 == 0 { format!("{whole} %") } else { format!("{whole},{:02} %", bp % 100) }
}

fn decimal_text(value: f64) -> String {
    let text = format!("{value:.3}");
    text.trim_end_matches('0').trim_end_matches('.').replace('.', ",")
}

/// A stored value as the person reads it.
fn shown(value: &Value, kind: Kind, shop: &[Category]) -> String {
    match (kind, value) {
        (_, Value::Null) => "—".to_string(),
        (_, Value::String(text)) if text.is_empty() => "—".to_string(),
        (Kind::Money, value) => value.as_i64().map_or_else(|| value.to_string(), euros),
        (Kind::Percent, value) => value.as_i64().map_or_else(|| value.to_string(), percent_text),
        (Kind::Units, value) => value.as_f64().map_or_else(|| value.to_string(), decimal_text),
        (Kind::Flag, value) => {
            (if value.as_bool().unwrap_or_else(|| value.as_i64() == Some(1)) { "Oui" } else { "Non" }).to_string()
        }
        (Kind::Date, Value::String(text)) => NaiveDate::parse_from_str(text.get(..10).unwrap_or(text), "%Y-%m-%d")
            .map(|day| day.format("%d/%m/%Y").to_string())
            .unwrap_or_else(|_| text.clone()),
        (Kind::Choice(words), Value::String(word)) => {
            words.iter().find(|(known, _)| known == word).map_or(word.clone(), |(_, shown)| shown.to_string())
        }
        (Kind::VehicleType, Value::String(key)) => {
            shop.iter().find(|category| &category.key == key).map_or(key.clone(), |category| category.label.clone())
        }
        (_, Value::String(text)) => text.clone(),
        (_, value) => value.to_string(),
    }
}

/// What the model gave, as the route takes it. An empty text empties the field.
fn sent(value: &Value, field: &Field, shop: &[Category]) -> Result<Value, String> {
    let wrong = || format!("Valeur inattendue pour « {} » : {value}.", field.name);
    if value.is_null() || value.as_str() == Some("") {
        return Ok(Value::Null);
    }
    let number = || value.as_f64().or_else(|| value.as_str().and_then(|t| t.replace(',', ".").trim().parse().ok()));
    let scaled = |scale: f64| -> Result<Value, String> {
        let n = number().ok_or_else(wrong)? * scale;
        if !n.is_finite() || n.abs() > 1e12 {
            return Err(wrong());
        }
        Ok(json!(n.round() as i64))
    };
    Ok(match field.kind {
        Kind::Text => json!(value.as_str().map(str::to_string).unwrap_or_else(|| value.to_string())),
        Kind::Money | Kind::Percent => scaled(100.0)?,
        Kind::Whole => scaled(1.0)?,
        Kind::Units => json!(number().filter(|n| n.is_finite() && n.abs() <= 1e9).ok_or_else(wrong)?),
        Kind::Date => {
            let text = value.as_str().ok_or_else(wrong)?;
            NaiveDate::parse_from_str(text, "%Y-%m-%d").map_err(|_| format!("« {} » s'écrit AAAA-MM-JJ.", field.name))?;
            json!(text)
        }
        Kind::Flag => json!(value.as_bool().ok_or_else(wrong)?),
        Kind::Choice(words) => {
            let word = value.as_str().ok_or_else(wrong)?;
            if !words.iter().any(|(known, _)| *known == word) {
                let known: Vec<&str> = words.iter().map(|(k, _)| *k).collect();
                return Err(format!("« {} » vaut {}.", field.name, known.join(", ")));
            }
            json!(word)
        }
        Kind::VehicleType => {
            let word = value.as_str().ok_or_else(wrong)?;
            let category = vehicle_categories::find(shop, word)
                .ok_or_else(|| format!("« {} » vaut {}.", field.name, vehicle_type_words(shop)))?;
            json!(category.key)
        }
    })
}

/// The values given, checked against the fields the action takes.
fn given<'a>(fields: &Map<String, Value>, allowed: &'a [Field], shop: &[Category]) -> Result<Vec<(&'a Field, Value)>, String> {
    if let Some(unknown) = fields.keys().find(|key| !allowed.iter().any(|f| f.name == key.as_str())) {
        let names: Vec<&str> = allowed.iter().map(|f| f.name).collect();
        return Err(format!("Champ inconnu « {unknown} » ; champs : {}.", names.join(", ")));
    }
    allowed
        .iter()
        .filter_map(|field| fields.get(field.name).map(|value| sent(value, field, shop).map(|value| (field, value))))
        .collect()
}

fn created(values: &[(&Field, Value)], shop: &[Category]) -> (Map<String, Value>, Vec<Change>) {
    let mut body = Map::new();
    let mut changes = Vec::new();
    for (field, value) in values.iter().filter(|(_, value)| !value.is_null()) {
        body.insert(field.key.to_string(), value.clone());
        changes.push(Change { label: field.label.to_string(), before: None, after: shown(value, field.kind, shop) });
    }
    (body, changes)
}

/// A record's fields as its route takes them back: a route replaces what it is not sent.
fn whole(current: &Value, kept: &[String]) -> Map<String, Value> {
    let mut body = Map::new();
    for key in kept {
        let key = key.as_str();
        let mut value = current.get(key).cloned().unwrap_or(Value::Null);
        if FLAGS.contains(&key) {
            if let Some(number) = value.as_i64() {
                value = json!(number != 0);
            }
        }
        if key == "variant_attrs" {
            if let Some(text) = value.as_str() {
                value = serde_json::from_str(text).unwrap_or(Value::Null);
            }
        }
        body.insert(key.to_string(), value);
    }
    body
}

/// The new values of an update, how they read before and after, and what the changed fields
/// hold now.
type Differences = (Map<String, Value>, Vec<Change>, Map<String, Value>);

fn differences(current: &Value, values: &[(&Field, Value)], shop: &[Category]) -> Result<Differences, String> {
    let (mut body, mut changes, mut before) = (Map::new(), Vec::new(), Map::new());
    for (field, value) in values {
        let was = current.get(field.key).cloned().unwrap_or(Value::Null);
        let (old, new) = (shown(&was, field.kind, shop), shown(value, field.kind, shop));
        if old == new {
            continue;
        }
        changes.push(Change { label: field.label.to_string(), before: Some(old), after: new });
        before.insert(field.key.to_string(), was);
        body.insert(field.key.to_string(), value.clone());
    }
    if changes.is_empty() {
        return Err("Rien ne changerait : la fiche porte déjà ces valeurs.".into());
    }
    Ok((body, changes, before))
}

fn required<'a>(target: &'a Option<Target>, what: &str) -> Result<&'a Target, String> {
    target.as_ref().ok_or_else(|| format!("Il manque {what} (une référence : {{source, row}} ou [client N])."))
}

fn present(body: &Map<String, Value>, keys: &[(&str, &str)]) -> Result<(), String> {
    match keys.iter().find(|(key, _)| body.get(*key).is_none_or(Value::is_null)) {
        Some((_, what)) => Err(format!("Il manque {what}.")),
        None => Ok(()),
    }
}

fn record(kind: &str, id: &str, label: impl Into<String>) -> Record {
    Record { kind: kind.to_string(), id: id.to_string(), label: label.into() }
}

fn text_of<'a>(body: &'a Map<String, Value>, key: &str) -> &'a str {
    body.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// Read what must be read and say what the action would change. Nothing is written.
pub async fn propose(api: &Api, asked: Asked) -> Result<Proposal, String> {
    let shop: Vec<Category> = serde_json::from_value(api.read("/api/vehicle-categories").await?).map_err(|e| e.to_string())?;
    let shop = shop.as_slice();
    let mut kept: &[&str] = &[];
    let (title, changes, method, path, body, unchanged, record) = match asked.action.as_str() {
        "create_client" => {
            let (body, changes) = created(&given(&asked.fields, CLIENT, shop)?, shop);
            present(&body, &[("last_name", "le nom (last_name)")])?;
            let name = format!("{} {}", text_of(&body, "last_name"), text_of(&body, "first_name")).trim().to_string();
            (format!("Créer le client {name}"), changes, "POST", "/api/clients".to_string(), body, None, record("client", "", name))
        }
        "update_client" => {
            let target = required(&asked.target, "le client (target)")?;
            let path = format!("/api/clients/{}", target.id);
            let (body, changes, before) = differences(&api.read(&path).await?, &given(&asked.fields, CLIENT, shop)?, shop)?;
            kept = CLIENT_KEPT;
            let check = Some((path.clone(), before));
            (format!("Modifier le client {}", target.label), changes, "PATCH", path, body, check, record("client", &target.id, &*target.label))
        }
        "create_vehicle" => {
            let owner = required(&asked.client, "le client (client)")?;
            let (body, changes) = created(&given(&asked.fields, VEHICLE, shop)?, shop);
            present(&body, &[("make", "la marque (make)"), ("model", "le modèle (model)")])?;
            let name = format!("{} {}", text_of(&body, "make"), text_of(&body, "model"));
            let path = format!("/api/clients/{}/vehicles", owner.id);
            (format!("Ajouter un véhicule à {}", owner.label), changes, "POST", path, body, None, record("vehicle", "", name))
        }
        "update_vehicle" => {
            let target = required(&asked.target, "le véhicule (target)")?;
            let path = format!("/api/vehicles/{}", target.id);
            let (body, changes, before) = differences(&api.read(&path).await?, &given(&asked.fields, VEHICLE, shop)?, shop)?;
            kept = VEHICLE_KEPT;
            let check = Some((path.clone(), before));
            (format!("Modifier le véhicule {}", target.label), changes, "PATCH", path, body, check, record("vehicle", &target.id, &*target.label))
        }
        "create_product" => {
            let (mut body, changes) = created(&given(&asked.fields, PRODUCT, shop)?, shop);
            present(&body, &[("name", "le nom (name)")])?;
            body.entry("unit").or_insert(json!("piece"));
            let name = text_of(&body, "name").to_string();
            (format!("Créer l'article {name}"), changes, "POST", "/api/products".to_string(), body, None, record("product", "", name))
        }
        "update_product" => {
            let target = required(&asked.target, "l'article (target)")?;
            let path = format!("/api/products/{}", target.id);
            let (body, changes, before) = differences(&api.read(&path).await?, &given(&asked.fields, PRODUCT, shop)?, shop)?;
            kept = PRODUCT_KEPT;
            let check = Some((path.clone(), before));
            (format!("Modifier l'article {}", target.label), changes, "PATCH", path, body, check, record("product", &target.id, &*target.label))
        }
        "stock_movement" => {
            let target = required(&asked.target, "l'article (target)")?;
            let fields = [
                field("kind", "Mouvement", Kind::Choice(MOVEMENTS)),
                field("quantity", "Quantité", Kind::Units),
                named("unit_cost", "unit_cost_ht_cents", "Coût unitaire HT", Kind::Money),
                field("reason", "Motif", Kind::Text),
            ];
            let (mut body, mut changes) = created(&given(&asked.fields, &fields, shop)?, shop);
            present(&body, &[("quantity", "la quantité (quantity)")])?;
            let quantity = body.remove("quantity").and_then(|q| q.as_f64()).unwrap_or_default();
            let milli = (quantity * 1000.0).round() as i64;
            if milli == 0 {
                return Err("La quantité est nulle.".into());
            }
            let product = api.read(&format!("/api/products/{}", target.id)).await?;
            let stock = product.get("stock_milli").and_then(Value::as_i64).unwrap_or_default();
            changes.push(Change {
                label: "Stock".into(),
                before: Some(decimal_text(stock as f64 / 1000.0)),
                after: decimal_text((stock + milli) as f64 / 1000.0),
            });
            body.entry("kind").or_insert(json!(if milli > 0 { "reception" } else { "adjustment" }));
            body.insert("product_id".into(), json!(target.id));
            body.insert("quantity_milli".into(), json!(milli));
            let title = format!("Mouvement de stock : {}", target.label);
            (title, changes, "POST", "/api/stock-movements".to_string(), body, None, record("product", &target.id, &*target.label))
        }
        "create_order" => {
            let owner = required(&asked.client, "le client (client)")?;
            let (mut body, mut changes) = created(&given(&asked.fields, ORDER, shop)?, shop);
            present(&body, &[("label", "l'intitulé (label)")])?;
            body.insert("client_id".into(), json!(owner.id));
            if let Some(vehicle) = &asked.vehicle {
                body.insert("vehicle_id".into(), json!(vehicle.id));
                changes.insert(0, Change { label: "Véhicule".into(), before: None, after: vehicle.label.clone() });
            }
            let label = text_of(&body, "label").to_string();
            let title = format!("Nouvel ordre de réparation pour {}", owner.label);
            (title, changes, "POST", "/api/workshop-orders".to_string(), body, None, record("order", "", label))
        }
        "update_order" => {
            let target = required(&asked.target, "l'ordre (target)")?;
            let path = format!("/api/workshop-orders/{}", target.id);
            let current = api.read(&path).await?;
            if current.get("status").and_then(Value::as_str) == Some("invoiced") {
                return Err("Cet ordre est facturé : il ne se modifie plus.".into());
            }
            // The order's route changes only what it is sent.
            let (body, changes, before) = differences(&current, &given(&asked.fields, ORDER, shop)?, shop)?;
            let check = Some((path.clone(), before));
            (format!("Modifier l'ordre {}", target.label), changes, "PATCH", path, body, check, record("order", &target.id, &*target.label))
        }
        "create_quote" => {
            let owner = required(&asked.client, "le client (client)")?;
            let (body, changes) = quote(api, &asked, owner, shop).await?;
            (format!("Nouveau devis pour {}", owner.label), changes, "POST", "/api/sales".to_string(), body, None, record("sale", "", "Devis"))
        }
        other => return Err(format!("Action inconnue : {other}.")),
    };
    Ok(Proposal {
        id: uuid::Uuid::new_v4().to_string(),
        action: asked.action,
        title,
        changes,
        request: Planned {
            method: method.to_string(),
            path,
            body: Value::Object(body),
            unchanged,
            kept: kept.iter().map(|key| key.to_string()).collect(),
            record,
        },
    })
}

/// A draft quote: it gets its number only when someone issues it on the sales screen.
async fn quote(api: &Api, asked: &Asked, owner: &Target, shop: &[Category]) -> Result<(Map<String, Value>, Vec<Change>), String> {
    let (mut body, mut changes) = created(&given(&asked.fields, &[field("notes", "Notes", Kind::Text)], shop)?, shop);
    if asked.lines.is_empty() || asked.lines.len() > 40 {
        return Err("Un devis proposé compte de 1 à 40 lignes (lines).".into());
    }
    let mut lines = Vec::new();
    for (index, line) in asked.lines.iter().enumerate() {
        let product = match &line.product {
            Some(target) => Some(api.read(&format!("/api/products/{}", target.id)).await?),
            None => None,
        };
        let of_product = |key: &str| product.as_ref().and_then(|p| p.get(key));
        let label = line
            .asked
            .label
            .clone()
            .or_else(|| of_product("name").and_then(Value::as_str).map(str::to_string))
            .filter(|l| !l.trim().is_empty())
            .ok_or("Une ligne a besoin d'un libellé ou d'un article.")?;
        let price = line
            .asked
            .unit_price_ttc
            .map(|euros| (euros * 100.0).round() as i64)
            .or_else(|| of_product("selling_price_ttc_cents").and_then(Value::as_i64))
            .ok_or_else(|| format!("La ligne « {label} » n'a pas de prix (unit_price_ttc)."))?;
        let vat = line
            .asked
            .vat_rate
            .map(|rate| (rate * 100.0).round() as i64)
            .or_else(|| of_product("vat_rate_bp").and_then(Value::as_i64))
            .unwrap_or(2000);
        let quantity = line.asked.quantity.unwrap_or(1.0);
        let possible = quantity > 0.0 && quantity <= 1e6;
        if !possible || !(0..=1_000_000_000).contains(&price) {
            return Err(format!("La ligne « {label} » a une quantité ou un prix impossible."));
        }
        changes.push(Change {
            label: format!("Ligne {}", index + 1),
            before: None,
            after: format!("{label} · {} × {} TTC · TVA {}", decimal_text(quantity), euros(price), percent_text(vat)),
        });
        lines.push(json!({
            "product_id": line.product.as_ref().map(|t| t.id.clone()),
            "label": label,
            "quantity_milli": (quantity * 1000.0).round() as i64,
            "unit_price_ht_cents": 0,
            "unit_price_ttc_cents": price,
            "vat_rate_bp": vat,
            "discount_bp": 0,
        }));
    }
    body.insert("client_id".into(), json!(owner.id));
    body.insert("vehicle_id".into(), json!(asked.vehicle.as_ref().map(|v| v.id.clone())));
    if let Some(vehicle) = &asked.vehicle {
        changes.insert(0, Change { label: "Véhicule".into(), before: None, after: vehicle.label.clone() });
    }
    body.insert("status".into(), json!("quote"));
    body.insert("lines".into(), Value::Array(lines));
    Ok((body, changes))
}

/// Send a confirmed proposal. The record it made or changed is returned.
pub async fn apply(api: &Api, request: &Planned) -> Result<Record, String> {
    let mut body = request.body.clone();
    if let Some((path, before)) = &request.unchanged {
        let current = api.read(path).await?;
        let moved = before.iter().any(|(key, was)| current.get(key).unwrap_or(&Value::Null) != was);
        if moved {
            return Err("La fiche a changé depuis la proposition : demandez-la de nouveau.".into());
        }
        // The record as it is now, with the changes: what someone else changed meanwhile stays.
        if !request.kept.is_empty() {
            let mut full = whole(&current, &request.kept);
            full.extend(body.as_object().cloned().unwrap_or_default());
            body = Value::Object(full);
        }
    }
    let method = Method::from_bytes(request.method.as_bytes()).map_err(|e| e.to_string())?;
    let answer = api.call(method, &request.path, Some(&body)).await?;
    let mut record = request.record.clone();
    if record.id.is_empty() {
        record.id = answer.get("id").and_then(Value::as_str).unwrap_or_default().to_string();
    }
    if record.kind == "sale" {
        if let Some(reference) = answer.get("reference").and_then(Value::as_str).filter(|r| !r.is_empty()) {
            record.label = reference.to_string();
        }
    }
    Ok(record)
}

/// How the model is told of the actions.
pub fn describe(shop: &[Category]) -> String {
    let text = "Propose une création ou une modification. Rien n'est écrit : la personne voit ce qui changerait et confirme elle-même sur le canevas ; n'annonce jamais que c'est fait.\n\
Les références (target, client, vehicle, product d'une ligne) désignent une fiche lue avec query : {source: \"q1\", row: 0}, ou [client 3].\n\
Actions et champs (montants en euros, TVA en %, dates AAAA-MM-JJ) :\n\
- create_client {fields: last_name*, first_name, phone, email, address, notes, is_company, contact_name, siren, vat_number} ; pour un professionnel : is_company vrai et la raison sociale dans last_name\n\
- update_client {target, fields: les mêmes}\n\
- create_vehicle {client, fields: make*, model*, vehicle_type (VEHICLE_TYPES), year, plate_number, vin_or_serial, odometer_value, notes}\n\
- update_vehicle {target, fields: les mêmes}\n\
- create_product {fields: name*, sku, brand, unit (piece|liter|meter|kg|hour|service), is_service, selling_price (TTC), purchase_price (HT), vat_rate, low_stock_threshold, is_active}\n\
- update_product {target, fields: les mêmes}\n\
- stock_movement {target: article, fields: quantity* (négative en sortie), kind (reception|adjustment), unit_cost (HT), reason}\n\
- create_order {client, vehicle?, fields: label*, status (pending|in_progress|ready), promised_at, mileage, planned_hours, notes}\n\
- update_order {target, fields: les mêmes}\n\
- create_quote {client, vehicle?, fields: notes, lines: [{product?, label?, quantity?, unit_price_ttc?, vat_rate?}]}\n\
Valider une facture, encaisser, annuler un paiement ou faire un avoir ne se propose pas : montre la fiche et dis de le faire à l'écran Ventes. Supprimer, clôturer, les paramètres et les comptes ne sont pas disponibles.";
    text.replace("VEHICLE_TYPES", &vehicle_type_words(shop))
}
