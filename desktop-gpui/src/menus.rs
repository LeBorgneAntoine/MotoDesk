//! The menus of the title bar.
//!
//! Each screen says which menus it offers (`menus()` on its page); the shell shows them in the
//! title bar and runs the entry whose keys are pressed. What is here is what the screens share:
//! how an entry reaches its page, the entries that go from one screen to another, and « Aide ».

use motodesk_ui::gpui::*;
use motodesk_ui::*;

use crate::printing;
use crate::router::{self, Router};
use crate::updates::VERSION;

/// The licences of what Motodesk is built with. Written by `motodesk-release licences`, whose
/// tests refuse a text that no longer matches the dependencies.
const LICENCES: &str = include_str!("../THIRD-PARTY-LICENSES.txt");

/// An entry that runs `run` on `page`. Nothing happens once the page is gone.
pub fn on<V: 'static>(page: &Entity<V>, run: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static) -> impl Fn(&mut Window, &mut App) + 'static {
    let page = page.downgrade();
    move |window, cx| {
        let _ = page.update(cx, |page, cx| run(page, window, cx));
    }
}

/// An entry that goes to another screen.
pub fn go(screen: &'static str) -> impl Fn(&mut Window, &mut App) + 'static {
    move |_, cx| Router::global(cx).update(cx, |router, cx| router.go(screen, cx))
}

/// An entry that goes to another screen and opens one of its panels there (`sale:new`).
pub fn go_panel(screen: &'static str, panel: &'static str) -> impl Fn(&mut Window, &mut App) + 'static {
    move |_, cx| Router::global(cx).update(cx, |router, cx| router.go_with(screen, [("panel", panel)], cx))
}

/// « Tableau de bord » and « L'Atelier », with their keys: the same from every screen that
/// lists them.
pub fn to_dashboard() -> MenuEntry {
    MenuEntry::new("Tableau de bord", go(router::DASHBOARD)).icon(IconName::LayoutDashboard).shortcut("Ctrl+1")
}

pub fn to_workshop() -> MenuEntry {
    MenuEntry::new("L'Atelier", go(router::ATELIER)).icon(IconName::Wrench).shortcut("Ctrl+2")
}

pub fn to_stock() -> MenuEntry {
    MenuEntry::new("Inventaire", go(router::STOCK)).icon(IconName::Package).shortcut("Ctrl+3")
}

const GETTING_STARTED: &str = "Ce qu'un administrateur règle avant la première vente. Sur un réseau local, rangez d'abord hors de ce poste la **clé de récupération** donnée à sa création.\n\n\
1. **Votre entreprise** — dans Paramètres : Entreprise, Contact, Légal & fiscal et Facturation. Tant qu'il manque une mention obligatoire, aucune facture ne peut être validée.\n\
2. **Les modèles d'impression** — ceux de la facture, du devis et du bon de livraison sont fournis : il n'y a rien à préparer pour imprimer. Adaptez-les, si vous voulez, dans Modèles.\n\
3. **L'équipe** — Employés : un compte par personne, administrateur ou employé.\n\
4. **Les sauvegardes** — Paramètres › Sauvegardes : choisissez un mot de passe (sans lui, aucune sauvegarde automatique n'est écrite) et un dossier de copie hors de ce poste. Gardez ce mot de passe hors de l'atelier : sans lui, une sauvegarde est illisible.\n\
5. **La caisse** — sur le poste qui encaisse : Paramètres › Caisse.\n\
6. **Vos fichiers existants** — Données › Import reprend par fichiers CSV les clients, catégories, produits avec leur stock, véhicules et ventes. Les ventes reprises n'entrent pas dans le journal fiscal.\n\n\
La cloche, en haut de la fenêtre, signale ce qui demande votre attention.";

/// One line for each screen of the rail, under the name the rail gives it.
const SCREENS: &str = "- **Tableau de bord** — les chiffres du moment et l'activité récente.\n\
- **Assistant** — des questions sur l'atelier, et des changements proposés que vous confirmez. Il lui faut internet et une clé OpenRouter (Paramètres › Assistant). Vos questions partent chez OpenRouter ; les données de l'atelier, seulement si le réglage « Données de l'atelier » l'autorise, et en mode protégé les noms et coordonnées sont remplacés par des repères (montants, prix d'achat et stock partent tels quels).\n\
- **Clients & Véhicules** — particuliers et professionnels, avec leurs véhicules.\n\
- **L'Atelier** — les ordres de réparation : En attente, En cours, Prêt. Un ordre passe à Facturé quand sa facture est validée.\n\
- **Parc VN/VO** — les véhicules à vendre, neufs et d'occasion.\n\
- **Inventaire** — produits et services, réceptions fournisseur, mouvements et stock bas.\n\
- **Ventes** — devis, factures et avoirs. Valider une facture lui donne son numéro et la scelle : une erreur se corrige ensuite par un avoir.\n\
- **Comptabilité** — journaux, TVA, FEC, clôtures et archives.\n\
- **Modèles** — la mise en page de ce qui s'imprime.\n\
- **Dossier partagé** — des fichiers sensibles, chiffrés, avec un accès choisi dossier par dossier.\n\
- **Employés** (administrateurs) — les comptes ; sur un réseau local, la clé de récupération et les postes.\n\
- **Données** (administrateurs) — les tables de la base, la console SQL et l'import.\n\
- **Paramètres** — l'entreprise et le poste. Sans être administrateur, seule l'apparence se change.";

const TROUBLE: &str = "- **Mot de passe oublié** — un employé en demande un nouveau à un administrateur. Sur un réseau local, si aucun administrateur ne peut plus se connecter : « Mot de passe perdu ? » à l'écran d'accès, avec la clé de récupération.\n\
- **Ajouter un poste au réseau local** — sur le nouveau poste, rejoignez le réseau avec un compte administrateur, un autre poste de l'atelier étant allumé. S'il n'est pas trouvé : « Indiquer l'adresse d'un poste » ; l'adresse se lit dans Paramètres › Synchronisation.\n\
- **Poste perdu ou volé** — Employés › Retirer ce poste, puis « Reconnecter ce poste » sur chacun des autres. Changez aussi les mots de passe.\n\
- **Remplacer un PC** — Paramètres › Sauvegardes › Exporter cet ordinateur ; sur le PC neuf, « Restaurer une sauvegarde » à l'écran d'accès.\n\
- **Une facture validée est fausse** — elle ne se modifie pas : établissez un avoir.\n\
- **Demander de l'aide** — Paramètres › Sauvegardes › Diagnostic : ouvrez le dossier des journaux et joignez-les à votre demande.";

const SHORTCUTS: &str = "- **Ctrl+N** — nouveau devis\n\
- **Ctrl+Maj+R** — nouvel ordre d'atelier\n\
- **Ctrl+Maj+C** — nouveau client\n\
- **Ctrl+1** — tableau de bord · **Ctrl+2** atelier · **Ctrl+3** stock\n\
- **F5** — actualiser · **Échap** — fermer le panneau\n\n\
Chaque écran rappelle ses propres raccourcis dans ses menus, en haut de la fenêtre.";

/// What « À propos » says.
fn about() -> String {
    format!(
        "Motodesk {VERSION} — gestion des ateliers et concessions de véhicules. Fonctionne hors ligne ; le réseau local et la synchronisation en ligne sont facultatifs.\n\n\
         Les factures, avoirs et tickets validés sont chaînés et signés dans un journal fiscal.\n\n\
         Motodesk est construit avec des composants libres : « Aide » › « Licences des composants libres »."
    )
}

/// Hand the licences to the program this PC reads text files with: far too long for a window.
fn open_licences(window: &mut Window, cx: &mut App) {
    match printing::write_text("Motodesk - licences des composants libres", LICENCES) {
        Ok(path) => printing::open(&path, cx),
        Err(_) => toast::error("Impossible d'ouvrir le texte des licences.", window, cx),
    }
}

/// One of the help windows: a title and a few lines.
fn open_help(title: &'static str, text: String, window: &mut Window, cx: &mut App) {
    Modal::new(title).width(px(600.)).open(
        window,
        cx,
        // A page longer than a small window scrolls, and its button stays in view.
        move |window, _| {
            element(div().id("help-scroll").max_h(window.viewport_size().height * 0.6).overflow_y_scroll().child(Prose::new("help-text", text.clone()).compact()))
        },
        |_, _| vec![element(Button::new("help-close").primary().label("Fermer").on_click(|_, window, cx| close_modal(window, cx)))],
    );
}

/// « Aide »: how to begin, what each screen is for, what to do when something goes wrong, the
/// shortcuts, and which version runs.
pub fn help() -> MenuGroup {
    MenuGroup::new(
        "Aide",
        vec![
            MenuEntry::new("Bien démarrer", |window, cx| open_help("Bien démarrer", GETTING_STARTED.to_string(), window, cx)).icon(IconName::FileText),
            MenuEntry::new("Les écrans", |window, cx| open_help("Les écrans", SCREENS.to_string(), window, cx)).icon(IconName::LayoutDashboard),
            MenuEntry::new("En cas de problème", |window, cx| open_help("En cas de problème", TROUBLE.to_string(), window, cx)).icon(IconName::Info),
            MenuEntry::new("Raccourcis clavier", |window, cx| open_help("Raccourcis clavier", SHORTCUTS.to_string(), window, cx))
                .icon(IconName::Keyboard)
                .shortcut("Ctrl+/"),
            MenuEntry::separator(),
            MenuEntry::new("Licences des composants libres", open_licences).icon(IconName::FileText),
            MenuEntry::new("À propos de Motodesk…", |window, cx| open_help("À propos de Motodesk", about(), window, cx)).icon(IconName::Info),
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::{LICENCES, SCREENS, SHORTCUTS, about};

    /// A screen added or renamed in the rail has its line in the help.
    #[test]
    fn the_help_has_a_line_for_every_screen() {
        for (_, label, _, _) in crate::shell::MODULES {
            assert!(SCREENS.contains(&format!("**{label}**")), "{label}");
        }
    }

    #[test]
    fn the_app_carries_the_licences_of_its_components() {
        // That the list is complete and current is checked where it is written (tools/release).
        for part in ["Composants libres", "Police Inter", "LICENSE-LUCIDE", "Textes de référence"] {
            assert!(LICENCES.to_lowercase().contains(&part.to_lowercase()), "{part}");
        }
    }

    #[test]
    fn the_help_names_the_version_and_the_keys() {
        assert!(about().starts_with(&format!("Motodesk {} — ", env!("CARGO_PKG_VERSION"))));
        for keys in ["Ctrl+N", "Ctrl+Maj+R", "Ctrl+Maj+C", "Ctrl+1", "F5"] {
            assert!(SHORTCUTS.contains(keys), "{keys}");
        }
    }
}
