# Architecture de l'assistant

L'assistant est un atelier de travail **dans** Motodesk : une conversation à gauche, un *canevas* à
droite. Il ne remplace pas les modules (clients, stock, caisse).

Domaine : *assistant*, *conversation*, *canevas*, *page*, *bloc*, *outil*, *repère*.

Le plan d'ensemble et ses phases sont dans [`PLAN.md`](PLAN.md). Ce document décrit ce qui est en
place.

## Le principe : le modèle dessine, l'application remplit

Le modèle ne recopie jamais un tableau. Il pose une question aux données, reçoit un identifiant
(`q1` : colonnes, nombre de lignes, sommes, premières lignes), puis décrit une page qui le désigne.
Les chiffres et les lignes affichés viennent de la base, pas du modèle.

Le modèle n'écrit ni HTML, ni script, ni SQL. Il choisit des blocs dans la bibliothèque native.

```text
Composer (interface)
    → POST /api/assistant/chat
        → boucle d'outils (8 tours au plus) ⇄ OpenRouter (SSE)
             ├─ query      catalogue fermé, valeurs liées, connexion en lecture seule
             ├─ show_page  blocs vérifiés, chiffres calculés par l'application
             └─ propose    un changement à confirmer, rien n'est écrit
    ← start · step · page · delta · done | error
```

| Où | Quoi |
| --- | --- |
| `motodesk-server/src/local_server/assistant.rs` | conversations, consigne, arrêt, une réponse à la fois |
| `…/assistant/agent.rs` | un échange avec le modèle, outils compris |
| `…/assistant/catalog.rs` | les jeux de données et leurs champs |
| `…/assistant/query.rs` | une question devient une requête, et sa réponse |
| `…/assistant/tools.rs` | `query`, `show_page`, `propose` |
| `…/assistant/actions.rs` | les changements proposables, et leur exécution une fois confirmés |
| `…/assistant/mask.rs` | le mode protégé |
| `…/assistant/access.rs` | ce qui peut être envoyé, choisi pour ce poste |
| `motodesk-client/src/assistant.rs` | les mêmes choses vues de l'interface |
| `desktop-gpui/src/pages/assistant/` | l'écran |

## Ce qui sort du poste

À OpenRouter, puis au fournisseur du modèle : les messages, la suite de la conversation, la
consigne, la description des outils et les résultats que le modèle peut lire. Chaque requête
demande `provider.data_collection = "deny"` : OpenRouter n'y route que des fournisseurs qui, d'après
lui, ne collectent pas les données. C'est une déclaration de ces fournisseurs, que l'application ne
vérifie pas, et elle ne dit rien de ce qu'OpenRouter garde lui-même. `zdr` (aucune conservation de
ce qui est envoyé) n'est pas demandé : il restreindrait le choix des modèles.

**Rien n'est envoyé avant qu'un administrateur ait choisi**, sur l'écran de l'assistant, après avoir
lu ce qui part. La route de conversation le refuse elle-même. Le choix est un fichier du poste
(`assistant.access.json`), pas un réglage d'atelier :

| Niveau | Le modèle lit |
| --- | --- |
| `off` | la conversation seule ; aucun outil ne lui est proposé |
| `protected` | les données, avec des repères pour ce qui touche à une personne |
| `full` | les données telles quelles |

L'assistant peut aussi être désactivé. Les outils ne sont offerts que si quelqu'un est connecté.

**Mode protégé.** Un nom, un téléphone, un e-mail, une adresse, une note devient `[client 3]`,
`[téléphone 1]`… La même valeur garde le même repère dans toute la conversation
(`assistant_tokens`), pour que le modèle puisse y revenir dans un filtre. Ce qu'il écrit est
retraduit avant l'écran, y compris au fil de l'eau. Ce que la personne **tape** part tel quel. Les
montants, les dates, les références, les prix d'achat, le stock et les marques et modèles de
véhicules partent tels quels. Le modèle reçoit dans les messages
suivants ses propres mots avec les repères (`assistant_messages.model_content`), jamais le texte
affiché. Une réponse écrite en accès complet n'est plus renvoyée si l'accès est réduit.

Chaque réponse garde exactement ce qui a été envoyé et son coût : « Ce qui a été envoyé ».

C'est une pseudonymisation, pas une anonymisation : les repères évitent d'envoyer les noms, mais un
montant, une date ou un véhicule peuvent encore désigner quelqu'un pour qui connaît l'atelier. Les
écrans le disent avant le premier message (`WHERE_IT_GOES`, `WHAT_IT_MAY_READ` et
`DataAccess::explained` dans `motodesk-client/src/assistant.rs`) ; le catalogue d'un champ texte
laissé en clair est gardé par le test `what_protected_mode_leaves_in_clear_has_been_chosen`.

## Les données

Jeux ouverts : `clients`, `payments`, `sales`, `sale_lines`, `vehicles`, `products`,
`stock_movements`, `workshop_orders`, `suppliers`, `shared_files`. Un champ qui n'est pas au
catalogue n'existe pas pour le modèle. Comptes, mots de passe, journal fiscal et réglages n'y sont
pas. Les fichiers partagés réservés aux administrateurs (leur dossier ou un dossier au-dessus) n'y
sont pour personne.

En mode protégé, outre les noms et coordonnées : immatriculations, numéros de série, mécaniciens,
intitulés d'ordre et libellés libres, fournisseurs, noms de fichiers et de dossiers. On n'ajoute pas de SQL libre, et la console SQL de l'écran Données n'est pas
réutilisée.

« Payé » veut dire encaissé : les paiements moins leurs annulations, datés comme les écrans de
comptabilité (les dix premiers caractères de `paid_at`). Un avoir seul ne le diminue pas.

La ligne sous le titre d'un tableau (période, filtres) est écrite par l'application d'après la
question exécutée, pas par le modèle.

## Blocs du canevas

| Bloc | Rendu |
| --- | --- |
| `heading`, `divider` | titre, filet |
| `text`, `callout` | markdown (`Prose`), encadré |
| `kpis` | rangée de `KpiTile`, valeurs calculées depuis une réponse |
| `table` | `DataTable` : tri par colonne, filtre, sommes ; un clic sur une ligne ouvre la fiche |
| `chart` | `Chart` du kit : barres, courbe ou anneau, une série |
| `card` | une ligne champ par champ (`InfoList`), avec « Ouvrir » |
| `timeline` | des entrées datées |
| `links` | écrans de l'application, ou adresses web montrées avec leur site |
| `image` | le logo, ou un fichier du dossier partagé |
| `question` | des réponses cliquables, envoyées comme message |
| `document` | l'aperçu d'une facture, d'un devis ou d'un avoir, avec les modèles d'impression |
| `columns` | deux ou trois colonnes de blocs |

Une page est gardée avec ses questions (`assistant_artifacts`, `kind = 'page'`). « Actualiser » les
repose à la base et recalcule les indicateurs, sans interroger aucun modèle ; les textes de la page
restent tels qu'ils ont été écrits.

## Sorties

| Sortie | Comment |
| --- | --- |
| PDF, impression | `motodesk_client::assistant::report` met la page sur des feuilles, écrites par le PDF de l'application ; toutes les lignes (20 000 au plus), en-têtes répétés, pages numérotées |
| CSV | un tableau, toutes ses lignes, point-virgule et marque UTF-8 ; un texte qui commencerait une formule est désarmé |
| Copier | le texte d'un bloc |

L'aperçu d'un document ne numérote rien et n'écrit rien au journal : imprimer une facture se fait
depuis l'écran Ventes, où l'impression est tracée. Ces sorties ne passent par aucun modèle.

## Règles dures

**Clé OpenRouter.** Jamais dans l'interface une fois saisie, jamais dans `app_settings` (ces lignes
sont répliquées). Keychain du système et fichier `openrouter.key` à côté de la base.

**Conversations.** SQLite local, pas un `EntityType` : elles ne se synchronisent pas.

**Écritures.** Le modèle n'écrit jamais. L'outil `propose` prépare un changement d'une liste
fermée (créer ou modifier un client, un véhicule, un article, un ordre de réparation, un mouvement
de stock, un devis non numéroté) ; le canevas montre chaque valeur avant et après, dessinée par
l'application. Seule la route de confirmation, appelée par le clic d'une personne connectée,
l'exécute, par les routes des écrans : mêmes règles, même réplication. Une proposition ne
s'exécute qu'une fois, expire après un jour, et est refusée si un champ qu'elle change a bougé
depuis ; les autres champs sont repris de la fiche telle qu'elle est au moment de confirmer
(`assistant/actions.rs`, `assistant_proposals`). Les actes fiscaux (valider, encaisser, annuler un
paiement, avoir) restent faits sur leurs écrans ; supprimer, clôturer, les réglages, les comptes, le
réseau et les sauvegardes ne sont pas offerts.

**Web.** Aucun accès, et aucune image du web n'est chargée d'elle-même. Un lien web d'un texte du
modèle montre son adresse et demande avant d'ouvrir le navigateur ; tout autre lien ne mène qu'à un
écran de l'application.
