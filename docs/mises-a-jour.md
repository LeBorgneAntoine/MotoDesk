# Mises à jour

Motodesk prévient quand une nouvelle version existe, montre ce qu'elle apporte, et l'installe quand un administrateur le décide. **Rien ne s'installe tout seul.**

## Ce que voit l'utilisateur

- Un bandeau « Nouvelle version disponible » apparaît pour les administrateurs, avec « Voir les nouveautés » (les notes de la version, c'est-à-dire sa section du `CHANGELOG.md`) et « Plus tard » (le bandeau revient le lendemain, ou tout de suite pour une version plus récente).
- **Paramètres › Sauvegardes › Mises à jour** : la version installée, « Rechercher une mise à jour », et un interrupteur pour la recherche automatique (au démarrage, puis toutes les 6 heures).
- Installer : l'application télécharge l'installateur, vérifie sa signature, se ferme, s'installe et se rouvre. Les données restent en place ; une copie de la base est faite avant sa mise à jour (dossier `pre-migration/`, les trois dernières sont gardées).
- Une recherche qui échoue (pas d'Internet) est silencieuse en automatique, et expliquée en manuel.

## Pourquoi on peut s'y fier

1. **Origine** : l'adresse de recherche est fixée dans le programme (`motodesk_client::updates::ENDPOINT`) : les versions publiées de ce dépôt GitHub, en HTTPS. Un test refuse toute autre adresse et tout transport non sécurisé.
2. **Signature** : chaque installateur est signé avec une clé privée que seul le mainteneur détient. Les clés publiques acceptées (celle qui signe les versions, et une de secours) sont **compilées dans l'application**. Un installateur dont aucune ne vérifie la signature n'est jamais lancé, d'où qu'il vienne : même un serveur compromis, ou un `latest.json` modifié, ne peut pas faire installer autre chose que ce que le mainteneur a signé. (Au pire, un `latest.json` modifié fait échouer la mise à jour ou en affiche de fausses notes, qui sont rendues sans HTML ni script.)
3. **Pas de retour en arrière** : seule une version strictement plus récente que celle qui tourne est proposée.
4. **Brouillon d'abord** : le workflow de publication crée une version *brouillon*, invisible des applications installées. Elle n'est proposée à personne tant que quelqu'un ne l'a pas relue et publiée.
5. **La clé reste à l'écart de la construction** : dans le workflow *Release*, la compilation et les tests tournent sans la clé et sans droit d'écriture sur le dépôt. Une seconde tâche, courte, signe l'installateur et crée le brouillon ; n'y tournent que deux actions de GitHub et l'outil de publication (`tools/release`).
6. **Vérifiable** : le code est public ; chaque version publiée porte aussi `SHA256SUMS.txt`.

Ce que la signature **ne** remplace **pas** : la signature de code Windows (Authenticode). Sans elle, Windows SmartScreen avertit à la **première installation manuelle** (« éditeur inconnu »). Les mises à jour suivantes, lancées par l'application, passent par la signature décrite ici.

## Publier une version

1. Mettre à jour la version dans `desktop-gpui/Cargo.toml` (le workflow vérifie qu'elle concorde avec le tag), puis lancer `cargo check -p motodesk-gpui` pour que `Cargo.lock` suive, et committer les deux.
2. Dans `CHANGELOG.md`, renommer `## [Non publié]` en `## [X.Y.Z] - AAAA-MM-JJ` (le workflow refuse une version sans section : c'est ce texte que les utilisateurs liront), puis rouvrir une section `[Non publié]` vide au-dessus.
3. Fusionner, puis pousser le tag : `git tag vX.Y.Z && git push origin vX.Y.Z`.
4. Le workflow *Release* construit et teste (sans cache : compter plus long qu'une vérification ordinaire), puis signe l'installateur, écrit `latest.json` et crée la version **brouillon**. Si seule la dernière tâche échoue (mot de passe de la clé, par exemple), « Re-run failed jobs » la reprend sans reconstruire, pendant 7 jours.
5. Relire le brouillon sur GitHub, télécharger l'installateur et l'essayer, puis **publier**. C'est cette publication qui rend la mise à jour visible aux applications installées. Un tag avec suffixe (`v1.2.0-rc.1`) est publié comme pré-version et jamais proposé.

## Les clés de signature

L'application accepte un installateur signé par **l'une des clés** de `crates/motodesk-client/src/updates/keys.rs` : la **clé de publication**, qui signe les versions, et la **clé de secours**, qui ne sert que si la première est perdue ou divulguée.

- Chacune se génère une seule fois, sur le poste du mainteneur (un mot de passe est demandé, différent pour chacune) : `cargo packager signer generate --path "$HOME\.motodesk\motodesk-updater.key"` pour la première, `…\motodesk-updater-secours.key` pour la seconde. Ce sont des clés minisign, au format de celles que produisait l'outillage Tauri : une clé déjà créée ainsi reste valable.
- Les **clés publiques** (le contenu des fichiers `.key.pub`) vont dans la liste de `keys.rs`. Elles ne sont pas secrètes.
- La **clé de publication** privée et son mot de passe vont dans les secrets du dépôt (`TAURI_SIGNING_PRIVATE_KEY`, `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` : ils gardent le nom sous lequel ils ont été créés) **et** dans une sauvegarde hors ligne (gestionnaire de mots de passe). GitHub ne rend jamais un secret : il ne tient pas lieu de sauvegarde.
- La **clé de secours** privée et son mot de passe ne vont **que** hors ligne, ailleurs que la sauvegarde de la première (sinon les deux se perdent ensemble). Jamais dans GitHub. Elle permet de signer une mise à jour acceptée partout : la protéger autant que l'autre.
- Ne jamais committer une clé privée.
- `motodesk-release sign` refuse une clé dont la moitié publique n'est pas dans la liste : une version signée ainsi serait refusée par tous les postes.

### Si la clé de publication est perdue ou divulguée

1. Générer une nouvelle clé de secours.
2. Dans `keys.rs`, retirer la clé perdue ou divulguée, garder l'ancienne clé de secours et ajouter la nouvelle.
3. Remplacer les deux secrets du dépôt par l'ancienne clé de secours et son mot de passe.
4. Publier une version.

L'ancienne clé de secours **devient la clé de publication, et le reste**. Un poste n'est proposé que la dernière version : s'il en a manqué, il ne connaît que les clés d'avant, et refuserait une version signée avec une clé apparue depuis. En cas de divulgation, les postes qui n'ont pas pris la mise à jour acceptent encore la clé divulguée : le leur demander sans attendre.

Une clé de secours perdue ou divulguée se remplace dans la liste à la version suivante. **Les deux clés privées perdues**, aucune installation ne peut plus être mise à jour automatiquement : il faudrait réinstaller à la main.

## Les actions des workflows

Chaque action GitHub est désignée par un **commit précis**, pas par un nom (`@v4`) que son auteur peut déplacer ; un test (`tools/release/tests/workflows.rs`) le vérifie. Elles ne se mettent donc plus à jour seules. Pour en changer : `gh api repos/<auteur>/<action>/commits/<version> --jq .sha`, puis remplacer le commit et le commentaire qui le suit. Pour `dtolnay/rust-toolchain`, prendre un commit de sa branche `master`.

## Limites connues

- Séparer la signature protège la clé et le dépôt, pas le contenu de l'installateur : une dépendance malveillante compilée dedans serait signée avec le reste. `cargo audit` ne signale que les failles connues.
- Windows uniquement.
- Les postes d'un même réseau local se mettent à jour un par un ; pendant ce temps ils peuvent tourner sur des versions différentes. Mettre à jour tous les postes dans la même journée.
- Une version installée ne se « désinstalle » pas par l'application : pour revenir en arrière, réinstaller l'installateur de la version précédente (les données migrées par la version plus récente peuvent ne plus s'ouvrir : voir la copie `pre-migration/`).
- Les notes affichées sont celles de la dernière version seulement, pas de toutes celles sautées.
