# Journal des modifications

Le format suit [Keep a Changelog](https://keepachangelog.com/fr/1.1.0/) et le
projet suit le [versionnage sémantique](https://semver.org/lang/fr/).

## [Non publié]

### Modifié
- **Nouvelle interface, native.** L'application n'est plus une page web dans une fenêtre : son interface est écrite en Rust (GPUI), plus rapide à ouvrir et à l'usage. Les écrans, les données, le journal fiscal et la synchronisation sont les mêmes ; les réglages de chaque poste (caisse, assistant) sont repris.
- Imprimer un document ou la clé de récupération ouvre désormais un PDF dans le lecteur du poste, d'où l'impression se lance. La trace au journal et la mention DUPLICATA sont inchangées.
- Les menus de chaque écran sont dans la barre de titre, avec leurs raccourcis.
- Premier démarrage : un poste neuf s'ouvre sur la création du réseau de l'atelier, sans compte ni connexion internet, avec de là les liens pour rejoindre un réseau existant ou restaurer une sauvegarde. Les comptes en ligne restent à un interrupteur.
- Deux réglages d'apparence disparaissent : les coins arrondis (tout est carré) et le flou.

### Ajouté
- Réseau local : un poste qui reçoit d'un autre un changement sur qui peut administrer (administrateur ajouté ou retiré, mot de passe d'administrateur changé, clé de récupération remplacée) le signale à ses administrateurs, et sur l'écran de connexion quand cela peut en empêcher un de se connecter. Une base de données modifiée à la main sur un poste ne se propage plus en silence ; elle n'est pas pour autant refusée.
- Mises à jour : l'application accepte aussi une clé de signature de secours, gardée hors ligne, pour pouvoir continuer à se mettre à jour si la clé principale est perdue.
- « Aide » › « Licences des composants libres » : les licences de tout ce avec quoi Motodesk est construit (bibliothèques, police, icônes) accompagnent désormais l'application.
- Clients professionnels : une fiche peut porter la raison sociale, le SIREN ou SIRET, le numéro de TVA et un contact ; la facture et le devis livrés les impriment.
- Catégories de véhicules modifiables : dans Parc VN/VO, un administrateur ajoute, renomme et choisit l'icône de chaque catégorie (Moto, Vélo et Électrique au départ) ; les fiches véhicule et produit proposent la même liste. Une roue remplace la voiture comme icône des véhicules.
- Assistant : posez une question sur l'atelier (« les clients qui ont payé plus de 300 € ce mois-ci ») et le canevas affiche indicateurs et tableau, remplis depuis vos données (clients, paiements, ventes). Avant le premier message, un administrateur choisit ce qui peut être envoyé : en mode protégé, noms, coordonnées, notes, plaques et fournisseurs sont remplacés par des repères, tandis que montants, prix d'achat, stock et dates partent tels quels. Sous chaque réponse, « Ce qui a été envoyé » et son coût ; une réponse en cours s'arrête d'un bouton.
- Assistant : tout l'atelier est consultable (véhicules, stock, lignes de vente, atelier, fournisseurs, fichiers partagés), avec graphiques, fiches, chronologies et images. Les tableaux se trient et se filtrent, un clic sur une ligne ouvre la fiche, et « Actualiser » relit les chiffres sans interroger le modèle.
- Assistant : toute page s'enregistre en PDF ou s'imprime, tout tableau s'exporte en CSV pour Excel, un texte se copie, et une facture ou un devis s'affiche en aperçu.
- Assistant : demandez de créer ou modifier un client, un véhicule, un article, un ordre de réparation, un mouvement de stock ou un devis. Il montre ce qui changerait ; rien n'est écrit avant que vous ne confirmiez.
- Centre de notifications dans la barre de titre : les bandeaux qui occupaient le haut des écrans y sont réunis, avec leurs actions. Une sauvegarde automatique qui échoue y est désormais signalée. Un employé n’y est plus envoyé vers des réglages réservés aux administrateurs.
- Sauvegardes copiées hors du poste : choisissez dans Réglages › Sauvegardes un dossier (clé USB, disque externe, réseau, dossier synchronisé) où chaque sauvegarde est aussi écrite. Une copie qui échoue est signalée, sans faire échouer la sauvegarde.
- Réseau local : liste des postes et « Retirer ce poste » pour un poste perdu ou volé. La clé du réseau change, l'administrateur choisit un nouveau mot de passe, et chaque autre poste est reconnecté par un administrateur (ses données sont conservées). Les autres administrateurs choisissent eux aussi un nouveau mot de passe avant de pouvoir ajouter ou reconnecter un poste : le poste retiré ne revient pas avec l'ancien. Un poste qui a perdu sa clé se reconnecte de la même façon.
- Sur un poste neuf, « Restaurer une sauvegarde » dès l'écran d'accès, sans créer d'abord un réseau.
- Réseau local : une clé de récupération est donnée à la création du réseau. Elle permet, depuis « Mot de passe perdu ? », de redonner l'accès à un compte ; elle est remplacée après usage et peut être renouvelée par un administrateur.
- Mises à jour : un bandeau « Nouvelle version disponible » (administrateurs) avec les notes de la version, installation en un clic, recherche manuelle ou automatique dans Réglages › Sauvegardes. Les installateurs sont signés ; l'application refuse tout installateur dont la signature ne correspond pas à sa clé publique. Voir `docs/mises-a-jour.md`.
- Licence : code source consultable, tous droits réservés (`LICENSE`).
- Audit des dépendances : un contrôle des failles connues (`cargo audit`, `npm audit`) à chaque changement de dépendances et chaque semaine. Les deux exceptions acceptées sont justifiées dans `.cargo/audit.toml`.
- Dossier partagé : un espace de fichiers sensibles (comptabilité, contrats, pièces d'identité) chiffrés sur le disque, copiés sur chaque poste du réseau local, avec un accès choisi dossier par dossier (administrateurs ou tous les employés) et un historique des accès. Voir `docs/dossier-partage.md`.
- Rappel de sauvegarde pour les administrateurs : bandeau « Données non sauvegardées » tant qu'aucune sauvegarde automatique n'est active (elles n'écrivent rien sans mot de passe) ou qu'elles se sont arrêtées.
- Installateur Windows (NSIS, sans droits administrateur) produit par l'intégration continue.
- Journaux : un fichier par jour (14 conservés) dans `%LOCALAPPDATA%\Motodesk\logs`, avec les plantages (panic) et leur origine ; carte « Diagnostic » dans Paramètres › Sauvegardes pour ouvrir le dossier.
- Workflow de publication : un tag `vX.Y.Z` construit l'installateur et prépare une version brouillon.

### Corrigé
- Le journal des modifications d'un poste, qui garde tout l'historique de l'atelier, grossit environ des deux tiers moins vite : une création ne mémorise plus la date et l'auteur de chacun de ses champs, que les autres postes retrouvent d'eux-mêmes. Les créations déjà faites ne changent pas.
- Réseau local : un poste dont l'horloge avait de l'avance ne fait plus gagner ses modifications sur celles, plus tardives, des autres postes, qui restaient alors chacun avec sa valeur. Une modification est datée après toutes celles que le poste connaît déjà pour la même fiche, et deux postes dont l'horloge diffère de plus de 5 minutes, qui n'échangeaient plus rien en silence, sont signalés dans la cloche avec l'écart.
- Aide : les textes ne parlent plus de « Motogest », l’ancien nom, et sont réécrits en trois pages : « Bien démarrer », « Les écrans » et « En cas de problème ».
- Un atelier neuf imprime devis et factures sans avoir d'abord ouvert l'écran Modèles. Les modèles de base supprimés ou archivés ne reviennent pas d'eux-mêmes, et tous les postes d'un réseau partagent les mêmes.
- Ticket de caisse : la TVA est détaillée par taux (base HT, TVA, TTC), et une entreprise en franchise y imprime sa mention (« TVA non applicable, art. 293 B du CGI »), avec un seul total et sans taux ni montant de TVA.
- Documents : une information absente n’imprime plus son libellé seul (« Tél. · », « VIN », « IBAN · BIC », « Réf. »), et la ligne vide ne prend plus de place. Un avoir n’affiche plus d’échéance, de reste dû ni de conditions de paiement.
- Import : mettre à jour des clients existants n’efface plus leur plafond d’encours sur les autres postes.
- Une erreur interne du service ne laisse plus un écran en attente sans fin : l’écran affiche une erreur et l’application reste utilisable.
- Documents : la facture et le devis livrés impriment la forme juridique, le capital et le RCS, la TVA détaillée par taux, la mention « TVA non applicable, art. 293 B du CGI » pour une entreprise en franchise (sans colonne ni tableau de TVA, avec un seul total), et un avoir nomme la facture qu’il corrige. La dénomination sociale saisie dans les réglages légaux est bien imprimée.
- Restauration : si un fichier ne peut pas être déplacé au démarrage (retenu par un antivirus, par exemple), la boutique reste telle qu’elle était, la restauration reste en attente et une notification le signale. Elle ne s’ouvre plus vide.
- La synchronisation, la sauvegarde automatique et les échanges entre postes ne s’arrêtent plus sans le dire après une erreur interne : la tâche repart seule et une notification le signale.
- Une coupure de courant ou un plantage de Windows ne fait plus perdre les dernières opérations enregistrées, comme un ticket déjà payé : chacune est écrite sur le disque avant d’être confirmée. En contrepartie, un gros import CSV est plus long.
- Connexion en ligne : les jetons de session ne sont plus écrits en clair sur le disque (fichier de session, et base locale quand le trousseau Windows ne peut pas les garder). Ils sont chiffrés pour votre compte Windows. Une session déjà ouverte le reste.
- Atelier : le tableau reste fluide avec des centaines d’ordres de réparation. Seules les cartes à l’écran sont dessinées.
- Catégories de véhicules : l’import CSV et l’assistant connaissent les catégories de l’atelier, et plus seulement Moto, Vélo et Électrique. Un véhicule repris à la vente d’un autre se range dans la catégorie choisie au lieu de « Moto », et un véhicule sans type prend la première catégorie.
- Les messages nomment l’écran « Paramètres », comme le menu (et non plus « Réglages »).
- Ventes et règlements entre postes : une facture, un ticket, un règlement ou un avoir est enregistré avec son annonce aux autres postes, ou pas du tout. Auparavant, un arrêt ou un disque plein juste après l’enregistrement les gardait sur ce seul poste, avec le stock, l’ordre de réparation et le véhicule vendu. Une facture réglée sur un poste s’affiche aussi « Payée » sur les autres.
- Parc VN/VO et Atelier : les listes ne s’arrêtent plus à 500 véhicules ou ordres de réparation, sans le dire. Les suivants étaient introuvables et les compteurs par catégorie faux.
- Ouverture : quand le cloud est injoignable, ou sur un atelier en comptes locaux, le fichier de session de ce poste (`auth.store.json`) ne suffit plus à ouvrir l’application. Écrit à la main, il la faisait s’ouvrir sans mot de passe ; le service doit désormais détenir lui-même la même session.
- Caisse : le mode « Simulateur (tests) » du terminal de paiement, réglé par défaut, est retiré. Il inscrivait avec chaque paiement par carte une référence d'autorisation inventée (« SIM-… »). La carte se valide comme avant, quand le terminal l'a acceptée.
- Enregistrer ne peut plus « échouer » alors que c’est enregistré : une réception de stock, une fiche client, un produit, un devis, un ordre de réparation ou un réglage est écrit avec son annonce aux autres postes, ou pas du tout. Auparavant, un disque plein ou une base occupée donnait une erreur pour une saisie pourtant gardée (ressaisie en double) et jamais envoyée aux autres postes. La reprise d’un véhicule est enregistrée avec sa facture, et la modification d’un fournisseur est de nouveau transmise.
- Une base dont certaines mises à jour avaient été enregistrées avec d'autres fins de ligne (versions de développement) s'ouvre de nouveau, au lieu de « migration 16 was previously applied but has been modified ».
- Console SQL : toutes les tables sont consultables sauf celles qui contiennent des secrets, quelle que soit la façon d'écrire la requête, et les colonnes secrètes restent masquées même sous un autre nom.
- Écran « Données » : une modification faite à la main ne reste plus sur un seul poste. La console SQL refuse désormais d'écrire dans les tables partagées entre les postes (elles restent consultables). « Vider la table » transmet aussi la suppression des règlements, fournisseurs, ordres de réparation et mouvements de stock, sans limite de 5 000 lignes ; les comptes et les réglages ne peuvent plus être vidés, leur suppression ne se transmettant pas.
- Réseau local : quand les postes ne se trouvent pas seuls, un nouveau poste peut être rattaché en saisissant l'adresse d'un autre (affichée dans Paramètres › Synchronisation). Les adresses se saisissent sans numéro de port ; l'exemple affiché jusque-là (`:17300`) ne pouvait joindre aucun poste.
- Réseau local : « Réinitialiser » un paramètre sur un poste le réinitialise aussi sur les autres (la demande restait en attente, et bloquait ensuite toute nouvelle valeur de ce paramètre). Quand deux postes changent le même paramètre, le changement le plus récent l'emporte partout, quel que soit l'ordre d'arrivée.
- Catalogue au complet : sur une facture, un devis ou un ordre de réparation, la liste « Article » propose tous les produits (et non plus les 500 ou 200 premiers) et se cherche par nom, référence ou marque, sans tenir compte des accents. L'inventaire et la caisse ne s'arrêtent plus à 500 et 2 000 produits ; la liste des ventes annonce les documents plus anciens et les affiche à la demande.
- Les erreurs courantes sont dites en français (mot de passe incorrect, session expirée, droits insuffisants, élément introuvable, disque plein, fichier bloqué, base occupée) au lieu de messages en anglais ou techniques ; le détail reste dans les journaux.
- Réseau local : les échanges entre postes sont désormais chiffrés (ils n'étaient que signés : clients, ventes et empreintes de mots de passe circulaient en clair). Tous les postes doivent être mis à jour ensemble.
- Réseau local : seul un administrateur peut ajouter un poste au réseau (le compte de n'importe quel employé suffisait).
- Réseau local : une coupure pendant la création du réseau ou l'adhésion d'un poste ne laisse plus le poste ni le réseau à moitié configurés ; un enregistrement de compte qui échoue ne le fait plus disparaître.
- Réseau local : un identifiant accentué (« Élodie ») fonctionne quelle que soit la casse saisie, y compris depuis un nouveau poste.
- Réseau local : ouvrir de nombreuses tentatives d'adhésion en même temps ne contourne plus le verrouillage après cinq essais.
- Réseau local : se déconnecter n'efface plus le secret du réseau (le poste cessait d'en faire partie au redémarrage suivant).
- Réseau local : « Synchroniser » (Paramètres › Synchronisation) ne déconnecte plus la personne connectée.
- Réseau local : vider « Raison sociale » dans les informations de l'entreprise l'efface bien (l'ancienne valeur restait).
- Réseau local : désactiver ou supprimer un compte, ou changer son mot de passe, ferme ses sessions ouvertes ; un changement de rôle s'applique sans se reconnecter.
- Restaurer une sauvegarde ne reconnecte plus la personne qui était connectée au moment de la sauvegarde.
- Réseau local : une vente en caisse ou un avoir déduit maintenant le stock sur les autres postes ; une fiche reçue avant ce à quoi elle se rattache (véhicule avant son client) n'est plus perdue ; un poste resté éteint récupère aussi les modifications plus anciennes que la dernière reçue.
- Réseau local : chaque poste détient désormais une copie du journal fiscal des autres (l'ouverture de caisse n'était jamais envoyée, et tout le reste était refusé).
- Restauration sans cloud : le poste repart avec une nouvelle caisse et une nouvelle série de numéros, pour ne jamais réattribuer un numéro de facture émis après la sauvegarde.
- Dépendances : mise à jour des bibliothèques réseau et TLS (rustls, quinn, url…) et de la lecture des anciennes sauvegardes ZIP, ainsi que des outils de développement (vite 6, vitest 4) : plus aucune faille connue côté application, ni côté outils.
- Restauration : le redémarrage qui applique une sauvegarde laissait la nouvelle instance sans service de données (elle héritait du port 17300 de l'ancienne). Les sockets d'écoute ne sont plus héritables, et le démarrage attend la libération des ports.
- Restauration : les clés de signature et le secret du réseau d'une sauvegarde étaient écrits dans le trousseau avant d'être vérifiés : une sauvegarde refusée pouvait remplacer la clé en service. Ils ne le sont plus qu'une fois la restauration certaine.
- Restauration : un fichier endommagé disait « mot de passe incorrect » ; le message cite maintenant les deux causes.
- Restauration : la date de dernière sauvegarde est conservée dans les données restaurées (le rappel de sauvegarde ne croit plus qu'aucune n'a jamais été faite).
- Importer des données, modifier les catégories de véhicules, saisir les adresses d’autres postes et relancer certains échanges : le service lui-même le refuse à qui n’est pas administrateur, au lieu de seulement le masquer à l’écran.

