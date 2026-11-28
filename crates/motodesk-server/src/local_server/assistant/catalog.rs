//! What the assistant may read: a closed list of datasets and their fields. A query can name
//! nothing else, and every field says whether it holds something about a person.

/// What a field holds, which decides how it is filtered, added up and shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Text,
    /// Cents.
    Money,
    /// A count.
    Integer,
    /// `YYYY-MM-DD`.
    Date,
    /// 0 or 1.
    Flag,
    /// A client: an identifier, shown by its name.
    Client,
    /// One of a short list of words the database holds.
    Choice(&'static [(&'static str, &'static str)]),
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Text => "text",
            Kind::Money => "money",
            Kind::Integer => "integer",
            Kind::Date => "date",
            Kind::Flag => "flag",
            Kind::Client => "client",
            Kind::Choice(_) => "choice",
        }
    }

    /// Whether a column of this kind adds up.
    pub fn adds_up(self) -> bool {
        matches!(self, Kind::Money | Kind::Integer)
    }
}

/// What about a person a field holds. In protected mode the model reads a placeholder instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Personal {
    Name,
    Phone,
    Email,
    Address,
    Note,
}

#[derive(Debug)]
pub struct Field {
    pub name: &'static str,
    pub label: &'static str,
    pub kind: Kind,
    /// The value, or for a client its identifier.
    pub sql: &'static str,
    /// What a client is shown by.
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

const fn client(sql: &'static str, shown: &'static str) -> Field {
    Field {
        name: "client",
        label: "Client",
        kind: Kind::Client,
        sql,
        shown: Some(shown),
        personal: Some(Personal::Name),
        about: "",
    }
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

pub static DATASETS: &[Dataset] = &[
    Dataset {
        name: "clients",
        label: "Clients",
        from: "clients c",
        base: "c.deleted_at IS NULL",
        fields: &[
            client("c.id", CLIENT_NAME),
            personal("phone", "Téléphone", "c.phone", Personal::Phone),
            personal("email", "E-mail", "c.email", Personal::Email),
            personal("address", "Adresse", "c.address", Personal::Address),
            personal("notes", "Notes", "c.notes", Personal::Note),
            field("created_on", "Créé le", Kind::Date, "substr(c.created_at, 1, 10)"),
            field(
                "vehicles",
                "Véhicules",
                Kind::Integer,
                "(SELECT COUNT(*) FROM vehicles v WHERE v.client_id = c.id AND v.deleted_at IS NULL)",
            ),
            field("credit_limit", "Plafond de crédit", Kind::Money, "c.credit_limit_cents"),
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
            noted(client("c.id", CLIENT_NAME), "vide pour un passage au comptoir"),
            client_phone(),
            client_email(),
            field("document", "Document", Kind::Text, "s.reference"),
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
            field("reference", "Référence", Kind::Text, "s.reference"),
            field("kind", "Type", Kind::Choice(DOCUMENT_KINDS), "s.document_kind"),
            field("status", "État", Kind::Choice(SALE_STATUSES), "s.status"),
            noted(
                field("validated", "Validé", Kind::Flag, "(s.locked_at IS NOT NULL)"),
                "seuls les documents validés comptent dans le chiffre d'affaires",
            ),
            client("c.id", CLIENT_NAME),
            client_phone(),
            client_email(),
            field("total_ht", "Total HT", Kind::Money, "s.total_ht_cents"),
            field("total_vat", "TVA", Kind::Money, "s.total_vat_cents"),
            noted(
                field("total_ttc", "Total TTC", Kind::Money, "s.total_ttc_cents"),
                "négatif pour un avoir",
            ),
            field("paid", "Réglé", Kind::Money, "COALESCE(p.paid, 0)"),
        ],
        default_columns: &["date", "reference", "client", "status", "total_ttc"],
        order: "s.sale_date DESC, s.reference DESC, s.id",
        about: "Devis, factures, tickets et avoirs.",
    },
];

pub fn dataset(name: &str) -> Option<&'static Dataset> {
    DATASETS.iter().find(|dataset| dataset.name == name)
}

/// The catalogue as the model reads it, in the description of the query tool.
pub fn describe() -> String {
    let mut out = String::new();
    for dataset in DATASETS {
        out.push_str(&format!("\n- {} : {}", dataset.name, dataset.about));
        for field in dataset.fields {
            out.push_str(&format!("\n  - {} ({})", field.name, field.kind.name()));
            if let Kind::Choice(words) = field.kind {
                let words: Vec<&str> = words.iter().map(|(word, _)| *word).collect();
                out.push_str(&format!(" = {}", words.join("|")));
            }
            if !field.about.is_empty() {
                out.push_str(&format!(" — {}", field.about));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_default_column_is_a_field() {
        for dataset in DATASETS {
            for name in dataset.default_columns {
                assert!(dataset.field(name).is_some(), "{}.{name}", dataset.name);
            }
        }
    }
}
