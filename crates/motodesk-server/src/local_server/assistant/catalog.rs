//! What the assistant may read: a closed list of datasets and their fields. A query can name
//! nothing else, and every field says whether it holds something about a person.

use crate::local_server::routes::vehicle_categories::Category;

/// A thing of the shop a value can point at, and that the screen can open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entity {
    Client,
    Vehicle,
    Product,
    Sale,
    Order,
    Supplier,
    /// A file of the shared folder.
    File,
}

impl Entity {
    pub fn name(self) -> &'static str {
        match self {
            Entity::Client => "client",
            Entity::Vehicle => "vehicle",
            Entity::Product => "product",
            Entity::Sale => "sale",
            Entity::Order => "order",
            Entity::Supplier => "supplier",
            Entity::File => "file",
        }
    }
}

/// What a field holds, which decides how it is filtered, added up and shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Text,
    /// Cents.
    Money,
    /// Cents too, but a price of one thing or a limit: adding them up means nothing.
    Price,
    /// A count: it adds up.
    Integer,
    /// A measure that does not add up: a mileage, a threshold.
    Number,
    /// A year: a number written without separators.
    Year,
    /// Thousandths of a unit.
    Quantity,
    /// `YYYY-MM-DD`.
    Date,
    /// 0 or 1.
    Flag,
    /// An identifier, shown by a name.
    Record(Entity),
    /// One of a short list of words the database holds.
    Choice(&'static [(&'static str, &'static str)]),
    /// One of the categories the shop sorts its vehicles into: its own list, which it edits.
    VehicleType,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Text => "text",
            Kind::Money | Kind::Price => "money",
            Kind::Integer => "integer",
            Kind::Number => "number",
            Kind::Year => "year",
            Kind::Quantity => "quantity",
            Kind::Date => "date",
            Kind::Flag => "flag",
            Kind::Record(entity) => entity.name(),
            Kind::Choice(_) | Kind::VehicleType => "choice",
        }
    }

    /// Whether a column of this kind adds up.
    pub fn adds_up(self) -> bool {
        matches!(self, Kind::Money | Kind::Integer | Kind::Quantity)
    }

    /// Whether its values are numbers.
    pub fn is_number(self) -> bool {
        matches!(self, Kind::Money | Kind::Price | Kind::Integer | Kind::Number | Kind::Year | Kind::Quantity)
    }

    /// Whether its values have an order to compare them by.
    pub fn is_ordered(self) -> bool {
        self.is_number() || self == Kind::Date
    }
}

/// What about a person a field holds. In protected mode the model reads a placeholder instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Personal {
    Name,
    Phone,
    Email,
    Address,
    /// Text typed freely, where anything about anyone may be.
    Note,
    Plate,
    Vin,
    /// A business's SIREN or VAT number, which for a sole trader names the person.
    Registration,
    /// Someone of the shop, at a supplier or at a customer's business.
    Person,
    Supplier,
    FileName,
}

#[derive(Debug)]
pub struct Field {
    pub name: &'static str,
    pub label: &'static str,
    pub kind: Kind,
    /// The value, or for a record its identifier.
    pub sql: &'static str,
    /// What a record is shown by.
    pub shown: Option<&'static str>,
    pub personal: Option<Personal>,
    /// A hint for the model.
    pub about: &'static str,
}

#[derive(Debug)]
pub struct Dataset {
    pub name: &'static str,
    pub label: &'static str,
    pub from: &'static str,
    /// Rows that exist for the shop.
    pub base: &'static str,
    pub fields: &'static [Field],
    /// What is listed when no column is asked for.
    pub default_columns: &'static [&'static str],
    /// The row's own order when none is asked for.
    pub order: &'static str,
    pub about: &'static str,
}

impl Dataset {
    pub fn field(&self, name: &str) -> Option<&'static Field> {
        self.fields.iter().find(|field| field.name == name)
    }
}

const fn field(name: &'static str, label: &'static str, kind: Kind, sql: &'static str) -> Field {
    Field { name, label, kind, sql, shown: None, personal: None, about: "" }
}

const fn personal(name: &'static str, label: &'static str, sql: &'static str, what: Personal) -> Field {
    Field { name, label, kind: Kind::Text, sql, shown: None, personal: Some(what), about: "" }
}

const fn record(name: &'static str, label: &'static str, entity: Entity, sql: &'static str, shown: &'static str) -> Field {
    Field { name, label, kind: Kind::Record(entity), sql, shown: Some(shown), personal: None, about: "" }
}

const fn private(mut field: Field, what: Personal) -> Field {
    field.personal = Some(what);
    field
}

const fn client(sql: &'static str) -> Field {
    private(record("client", "Client", Entity::Client, sql, CLIENT_NAME), Personal::Name)
}

/// How to reach a client, beside what the rows are about: one list instead of two.
const fn client_phone() -> Field {
    noted(
        personal("client_phone", "Téléphone", "c.phone", Personal::Phone),
        "du client ; avec group_by, l'ajouter à côté de client",
    )
}

const fn client_email() -> Field {
    noted(
        personal("client_email", "E-mail", "c.email", Personal::Email),
        "du client ; avec group_by, l'ajouter à côté de client",
    )
}

const fn noted(mut field: Field, about: &'static str) -> Field {
    field.about = about;
    field
}

const CLIENT_NAME: &str = "TRIM(COALESCE(c.last_name, '') || ' ' || COALESCE(c.first_name, ''))";
const VEHICLE_NAME: &str = "TRIM(v.make || ' ' || v.model)";
const PRODUCT_NAME: &str = "p.name || COALESCE(' · ' || NULLIF(p.variant_label, ''), '')";
const DOCUMENT_NAME: &str = "COALESCE(NULLIF(s.reference, ''), 'Brouillon')";
const ORDER_NAME: &str = "COALESCE(NULLIF(o.label, ''), 'Ordre sans intitulé')";

pub const METHODS: &[(&str, &str)] = &[
    ("cash", "Espèces"),
    ("card", "Carte"),
    ("cheque", "Chèque"),
    ("transfer", "Virement"),
    ("credit", "Crédit"),
    ("other", "Autre"),
];

pub const DOCUMENT_KINDS: &[(&str, &str)] = &[
    ("invoice", "Facture"),
    ("receipt", "Ticket"),
    ("credit_note", "Avoir"),
    ("quote", "Devis"),
];

pub const SALE_STATUSES: &[(&str, &str)] = &[
    ("draft", "Brouillon"),
    ("quote", "Devis"),
    ("invoice", "Facturée"),
    ("receipt", "Ticket"),
    ("paid", "Payée"),
    ("credit_note", "Avoir"),
];

pub const ORDER_STATUSES: &[(&str, &str)] = &[
    ("pending", "En attente"),
    ("in_progress", "En cours"),
    ("ready", "Prêt"),
    ("invoiced", "Facturé"),
];

pub const MOVEMENT_KINDS: &[(&str, &str)] = &[
    ("reception", "Réception"),
    ("adjustment", "Ajustement"),
    ("inventory", "Inventaire"),
    ("sale", "Vente"),
    ("credit", "Avoir"),
];

pub static DATASETS: &[Dataset] = &[
    Dataset {
        name: "clients",
        label: "Clients",
        from: "clients c",
        base: "c.deleted_at IS NULL",
        fields: &[
            client("c.id"),
            personal("phone", "Téléphone", "c.phone", Personal::Phone),
            personal("email", "E-mail", "c.email", Personal::Email),
            personal("address", "Adresse", "c.address", Personal::Address),
            personal("notes", "Notes", "c.notes", Personal::Note),
            field("is_company", "Professionnel", Kind::Flag, "c.is_company"),
            personal("contact", "Contact", "c.contact_name", Personal::Person),
            personal("siren", "SIREN", "c.siren", Personal::Registration),
            personal("vat_number", "N° TVA", "c.vat_number", Personal::Registration),
            field("created_on", "Créé le", Kind::Date, "substr(c.created_at, 1, 10)"),
            field(
                "vehicles",
                "Véhicules",
                Kind::Integer,
                "(SELECT COUNT(*) FROM vehicles v WHERE v.client_id = c.id AND v.deleted_at IS NULL)",
            ),
            field("credit_limit", "Plafond de crédit", Kind::Price, "c.credit_limit_cents"),
            field("credit_blocked", "Crédit bloqué", Kind::Flag, "c.credit_blocked"),
        ],
        default_columns: &["client", "phone", "email"],
        order: "c.last_name, c.first_name, c.id",
        about: "Les fiches clients.",
    },
    Dataset {
        name: "payments",
        label: "Paiements",
        from: "payments p LEFT JOIN sales s ON s.id = p.sale_id \
               LEFT JOIN clients c ON c.id = COALESCE(p.client_id, s.client_id)",
        base: "p.deleted_at IS NULL AND p.paid_at IS NOT NULL",
        fields: &[
            // Dated as the accounting screens date it.
            field("date", "Date", Kind::Date, "substr(p.paid_at, 1, 10)"),
            noted(
                field("amount", "Montant", Kind::Money, "p.amount_cents"),
                "encaissé ; négatif pour une annulation",
            ),
            field("method", "Moyen", Kind::Choice(METHODS), "p.method"),
            noted(client("c.id"), "vide pour un passage au comptoir"),
            client_phone(),
            client_email(),
            record("document", "Document", Entity::Sale, "s.id", DOCUMENT_NAME),
            field("document_kind", "Type", Kind::Choice(DOCUMENT_KINDS), "s.document_kind"),
        ],
        default_columns: &["date", "client", "document", "method", "amount"],
        order: "p.paid_at DESC, p.id",
        about: "L'argent reçu, annulations déduites. C'est la source de ce qu'un client a payé.",
    },
    Dataset {
        name: "sales",
        label: "Ventes",
        from: "sales s LEFT JOIN clients c ON c.id = s.client_id \
               LEFT JOIN (SELECT sale_id, SUM(amount_cents) AS paid FROM payments \
                          WHERE deleted_at IS NULL GROUP BY sale_id) p ON p.sale_id = s.id",
        base: "s.deleted_at IS NULL",
        fields: &[
            field("date", "Date", Kind::Date, "s.sale_date"),
            record("reference", "Document", Entity::Sale, "s.id", DOCUMENT_NAME),
            field("kind", "Type", Kind::Choice(DOCUMENT_KINDS), "s.document_kind"),
            field("status", "État", Kind::Choice(SALE_STATUSES), "s.status"),
            noted(
                field("validated", "Validé", Kind::Flag, "(s.locked_at IS NOT NULL)"),
                "seuls les documents validés comptent dans le chiffre d'affaires",
            ),
            client("c.id"),
            client_phone(),
            client_email(),
            field("total_ht", "Total HT", Kind::Money, "s.total_ht_cents"),
            field("total_vat", "TVA", Kind::Money, "s.total_vat_cents"),
            noted(
                field("total_ttc", "Total TTC", Kind::Money, "s.total_ttc_cents"),
                "négatif pour un avoir",
            ),
            field("paid", "Réglé", Kind::Money, "COALESCE(p.paid, 0)"),
            noted(
                field(
                    "due",
                    "Reste dû",
                    Kind::Money,
                    "(CASE WHEN s.locked_at IS NOT NULL AND s.document_kind <> 'credit_note' \
                      THEN MAX(COALESCE(s.total_ttc_cents, 0) - COALESCE(p.paid, 0), 0) ELSE 0 END)",
                ),
                "ce qui reste à encaisser d'un document validé, avoirs non déduits",
            ),
        ],
        default_columns: &["date", "reference", "client", "status", "total_ttc"],
        order: "s.sale_date DESC, s.reference DESC, s.id",
        about: "Devis, factures, tickets et avoirs.",
    },
    Dataset {
        name: "sale_lines",
        label: "Lignes de vente",
        from: "sale_lines l JOIN sales s ON s.id = l.sale_id LEFT JOIN products p ON p.id = l.product_id \
               LEFT JOIN clients c ON c.id = s.client_id",
        base: "l.deleted_at IS NULL AND s.deleted_at IS NULL",
        fields: &[
            field("date", "Date", Kind::Date, "s.sale_date"),
            record("document", "Document", Entity::Sale, "s.id", DOCUMENT_NAME),
            field("document_kind", "Type", Kind::Choice(DOCUMENT_KINDS), "s.document_kind"),
            field("validated", "Validé", Kind::Flag, "(s.locked_at IS NOT NULL)"),
            client("c.id"),
            noted(record("product", "Article", Entity::Product, "p.id", PRODUCT_NAME), "vide pour une ligne libre"),
            personal("label", "Libellé", "l.label", Personal::Note),
            field("quantity", "Quantité", Kind::Quantity, "l.quantity_milli"),
            field("total_ttc", "Total TTC", Kind::Money, "l.line_total_ttc_cents"),
        ],
        default_columns: &["date", "document", "product", "quantity", "total_ttc"],
        order: "s.sale_date DESC, s.id, l.position",
        about: "Ce qui a été vendu, ligne par ligne : pour les articles les plus vendus.",
    },
    Dataset {
        name: "vehicles",
        label: "Véhicules",
        from: "vehicles v LEFT JOIN clients c ON c.id = v.client_id",
        base: "v.deleted_at IS NULL",
        fields: &[
            record("vehicle", "Véhicule", Entity::Vehicle, "v.id", VEHICLE_NAME),
            field("type", "Type", Kind::VehicleType, "v.vehicle_type"),
            field("make", "Marque", Kind::Text, "v.make"),
            field("model", "Modèle", Kind::Text, "v.model"),
            field("year", "Année", Kind::Year, "v.year"),
            personal("plate", "Immatriculation", "v.plate_number", Personal::Plate),
            personal("vin", "N° de série", "v.vin_or_serial", Personal::Vin),
            field("odometer", "Compteur", Kind::Number, "v.odometer_value"),
            client("c.id"),
            client_phone(),
            noted(field("for_sale", "En vente", Kind::Flag, "v.is_stock"), "au parc, à vendre"),
            field("purchase_price", "Achat HT", Kind::Money, "v.purchase_price_ht_cents"),
            field("selling_price", "Prix TTC", Kind::Money, "v.selling_price_ttc_cents"),
            field("created_on", "Créé le", Kind::Date, "substr(v.created_at, 1, 10)"),
            personal("notes", "Notes", "v.notes", Personal::Note),
        ],
        default_columns: &["vehicle", "year", "plate", "client"],
        order: "v.make, v.model, v.id",
        about: "Les véhicules des clients et ceux du parc à vendre.",
    },
    Dataset {
        name: "products",
        label: "Articles",
        from: "products p LEFT JOIN categories k ON k.id = p.category_id",
        base: "p.deleted_at IS NULL",
        fields: &[
            record("product", "Article", Entity::Product, "p.id", PRODUCT_NAME),
            field("sku", "Référence", Kind::Text, "p.sku"),
            field("brand", "Marque", Kind::Text, "p.brand"),
            field("category", "Catégorie", Kind::Text, "k.name"),
            field("service", "Prestation", Kind::Flag, "p.is_service"),
            field("active", "Actif", Kind::Flag, "p.is_active"),
            field("stock", "Stock", Kind::Quantity, "p.stock_milli"),
            field("threshold", "Seuil", Kind::Number, "p.low_stock_threshold"),
            field(
                "low_stock",
                "Stock bas",
                Kind::Flag,
                "(p.is_service = 0 AND p.low_stock_threshold IS NOT NULL AND p.stock_milli <= p.low_stock_threshold * 1000)",
            ),
            field("selling_price", "Prix TTC", Kind::Price, "p.selling_price_ttc_cents"),
            field("purchase_price", "Achat HT", Kind::Price, "p.purchase_price_ht_cents"),
            noted(
                field(
                    "stock_value",
                    "Valeur d'achat",
                    Kind::Money,
                    "(p.stock_milli * COALESCE(p.purchase_price_ht_cents, 0) / 1000)",
                ),
                "stock × prix d'achat HT",
            ),
        ],
        default_columns: &["product", "sku", "stock", "selling_price"],
        order: "p.name, p.id",
        about: "Le catalogue et le stock.",
    },
    Dataset {
        name: "stock_movements",
        label: "Mouvements de stock",
        from: "stock_movements m JOIN products p ON p.id = m.product_id LEFT JOIN suppliers f ON f.id = m.supplier_id",
        base: "m.deleted_at IS NULL",
        fields: &[
            field("date", "Date", Kind::Date, "substr(m.created_at, 1, 10)"),
            record("product", "Article", Entity::Product, "p.id", PRODUCT_NAME),
            field("kind", "Mouvement", Kind::Choice(MOVEMENT_KINDS), "m.kind"),
            noted(field("quantity", "Quantité", Kind::Quantity, "m.quantity_milli"), "négative en sortie"),
            field("unit_cost", "Coût unitaire HT", Kind::Price, "m.unit_cost_ht_cents"),
            private(record("supplier", "Fournisseur", Entity::Supplier, "f.id", "f.name"), Personal::Supplier),
            personal("reason", "Motif", "m.reason", Personal::Note),
        ],
        default_columns: &["date", "product", "kind", "quantity"],
        order: "m.created_at DESC, m.id",
        about: "Entrées et sorties de stock.",
    },
    Dataset {
        name: "workshop_orders",
        label: "Ordres de réparation",
        from: "workshop_orders o LEFT JOIN clients c ON c.id = o.client_id \
               LEFT JOIN vehicles v ON v.id = o.vehicle_id LEFT JOIN sales s ON s.id = o.sale_id",
        base: "o.deleted_at IS NULL",
        fields: &[
            private(record("order", "Ordre", Entity::Order, "o.id", ORDER_NAME), Personal::Note),
            field("status", "État", Kind::Choice(ORDER_STATUSES), "o.status"),
            client("c.id"),
            client_phone(),
            record("vehicle", "Véhicule", Entity::Vehicle, "v.id", VEHICLE_NAME),
            field("received_on", "Reçu le", Kind::Date, "substr(o.received_at, 1, 10)"),
            field("promised_on", "Promis le", Kind::Date, "substr(o.promised_at, 1, 10)"),
            personal("mechanic", "Mécanicien", "o.assigned_to", Personal::Person),
            field("mileage", "Kilométrage", Kind::Number, "o.mileage"),
            record("invoice", "Facture", Entity::Sale, "s.id", DOCUMENT_NAME),
            personal("notes", "Notes", "o.notes", Personal::Note),
        ],
        default_columns: &["order", "status", "client", "vehicle", "promised_on"],
        order: "o.received_at DESC, o.id",
        about: "L'atelier.",
    },
    Dataset {
        name: "suppliers",
        label: "Fournisseurs",
        from: "suppliers f",
        base: "f.deleted_at IS NULL",
        fields: &[
            private(record("supplier", "Fournisseur", Entity::Supplier, "f.id", "f.name"), Personal::Supplier),
            personal("contact", "Contact", "f.contact", Personal::Person),
            personal("phone", "Téléphone", "f.phone", Personal::Phone),
            personal("email", "E-mail", "f.email", Personal::Email),
            personal("address", "Adresse", "f.address", Personal::Address),
            personal("notes", "Notes", "f.notes", Personal::Note),
        ],
        default_columns: &["supplier", "contact", "phone", "email"],
        order: "f.name, f.id",
        about: "Les fournisseurs.",
    },
    Dataset {
        name: "shared_files",
        label: "Fichiers partagés",
        from: "shared_files d JOIN shared_folders r ON r.id = d.folder_id",
        // Only what everyone of the shop may see: nothing in a folder kept to administrators,
        // nor below one.
        base: "d.deleted_at IS NULL AND d.state = 'ready' AND r.deleted_at IS NULL AND d.folder_id NOT IN (\
               WITH RECURSIVE hidden(id) AS (\
                   SELECT id FROM shared_folders WHERE visibility <> 'everyone' OR deleted_at IS NOT NULL \
                   UNION SELECT f.id FROM shared_folders f JOIN hidden h ON f.parent_id = h.id\
               ) SELECT id FROM hidden)",
        fields: &[
            private(record("file", "Fichier", Entity::File, "d.id", "d.name"), Personal::FileName),
            personal("folder", "Dossier", "r.name", Personal::FileName),
            field("type", "Type", Kind::Text, "d.mime"),
            field("size", "Taille (octets)", Kind::Integer, "d.size_bytes"),
            field("added_on", "Ajouté le", Kind::Date, "substr(d.created_at, 1, 10)"),
        ],
        default_columns: &["file", "folder", "added_on"],
        order: "d.created_at DESC, d.id",
        about: "Les fichiers du dossier partagé visibles de tous (type image/… pour une photo).",
    },
];

pub fn dataset(name: &str) -> Option<&'static Dataset> {
    DATASETS.iter().find(|dataset| dataset.name == name)
}

/// The shop's categories as the model reads them: what it writes, and what the person calls it.
pub fn vehicle_type_words(shop: &[Category]) -> String {
    let words: Vec<String> = shop.iter().map(|category| format!("{} « {} »", category.key, category.label)).collect();
    words.join("|")
}

/// The catalogue as the model reads it, in the description of the query tool.
pub fn describe(shop: &[Category]) -> String {
    let mut out = String::new();
    for dataset in DATASETS {
        out.push_str(&format!("\n- {} : {}", dataset.name, dataset.about));
        let fields: Vec<String> = dataset
            .fields
            .iter()
            .map(|field| {
                let mut text = format!("{} ({}", field.name, field.kind.name());
                if let Kind::Choice(words) = field.kind {
                    let words: Vec<&str> = words.iter().map(|(word, _)| *word).collect();
                    text.push_str(&format!(" = {}", words.join("|")));
                }
                if field.kind == Kind::VehicleType {
                    text.push_str(&format!(" = {}", vehicle_type_words(shop)));
                }
                if !field.about.is_empty() {
                    text.push_str(&format!(" ; {}", field.about));
                }
                text.push(')');
                text
            })
            .collect();
        out.push_str(&format!("\n  {}", fields.join(", ")));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What protected mode leaves in clear among the texts and the names of records. A text field
    /// added to the catalog must be put here on purpose: if it can name someone, mark it `personal`.
    #[test]
    fn what_protected_mode_leaves_in_clear_has_been_chosen() {
        let mut clear: Vec<String> = DATASETS
            .iter()
            .flat_map(|dataset| {
                dataset
                    .fields
                    .iter()
                    .filter(|field| field.personal.is_none() && matches!(field.kind, Kind::Text | Kind::Record(_)))
                    .map(move |field| format!("{}.{}", dataset.name, field.name))
            })
            .collect();
        clear.sort();
        // Document references, product and vehicle names, brands, categories, SKUs and file types:
        // the shop's catalogue and numbering, not people.
        assert_eq!(
            clear,
            [
                "payments.document",
                "products.brand",
                "products.category",
                "products.product",
                "products.sku",
                "sale_lines.document",
                "sale_lines.product",
                "sales.reference",
                "shared_files.type",
                "stock_movements.product",
                "vehicles.make",
                "vehicles.model",
                "vehicles.vehicle",
                "workshop_orders.invoice",
                "workshop_orders.vehicle",
            ]
        );
    }

    #[test]
    fn every_default_column_is_a_field_and_every_record_is_shown_by_something() {
        for dataset in DATASETS {
            for name in dataset.default_columns {
                assert!(dataset.field(name).is_some(), "{}.{name}", dataset.name);
            }
            for field in dataset.fields {
                assert_eq!(field.shown.is_some(), matches!(field.kind, Kind::Record(_)), "{}.{}", dataset.name, field.name);
            }
        }
    }
}
