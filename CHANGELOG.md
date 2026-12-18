# Changelog

Toutes les modifications notables de ce projet sont documentées ici.

Le format suit [Keep a Changelog](https://keepachangelog.com/fr/1.1.0/)
et le projet respecte le [Versionnage sémantique](https://semver.org/lang/fr/) :
`MAJEUR.MINEUR.CORRECTIF`, tags Git `vX.Y.Z` identiques à la version de `Cargo.toml`.

## [Non publié]

## [0.3.1] - 2026-12-18

### Ajouté
- Page « Routes » : deux vues au choix (gardée d'une ouverture à l'autre) : colonne, et schéma en cercle où les liens traversent le cercle. Au survol d'un lien, une case montre le trafic de ses deux cartes ; un lien sélectionné se supprime aussi avec la touche Suppr.
- Vue détaillée du trafic (clic sur la mini-courbe d'une carte) : courbe des 5 dernières minutes avec graduations et lecture au survol, débits actuel / moyen / pic, volumes depuis l'ouverture, et communications de la carte (programme, protocole, adresses locale et distante, état), relues toutes les deux secondes.
- Renommer une carte : nom propre au programme, ou aussi dans le système (nom de la connexion sous Windows, connexion NetworkManager sous Linux) ; profils et liens de routage suivent le nouveau nom.
- Classe de l'adresse IPv4 (A, B, C, D, E) et son usage (privée, publique, secours, CGNAT…) dans la fiche et les détails de chaque carte.
- Icône d'un port RJ45 pour les cartes Ethernet physiques ; l'icône de chaque carte se colore quand des données passent, et se grise quand la carte est déconnectée.

### Corrigé
- Page « Routes » : les noms longs de cartes chevauchaient l'état du routage ; le nom est raccourci (complet au survol) et l'état passe sur la seconde ligne. Le symbole entre les deux cartes d'un lien s'affichait comme un carré.
- Le type d'une carte (virtuelle, Ethernet, Wi-Fi…) ne dépend plus de son nom quand le système dit si c'est un matériel réel : renommer une carte ne change plus son type.
- Bandeaux (par exemple « Pas de réponse DHCP ») qui dépassaient du cadre (correction du kit Rusty Suite v0.26.2).

## [0.3.0] - 2026-12-17

### Ajouté
- Page « Routes » : les cartes du PC en colonne ; tirer d'une carte vers une autre crée un lien de routage (le PC fait passer le trafic d'un réseau à l'autre, après confirmation). Chaque lien est un arc de couleur placé pour ne croiser aucun autre arc ; survol éclairé, clic = sélection avec effet néon, lien en pointillés si le routage n'est pas actif. Windows : propriété `Forwarding` des interfaces (WMI) ; Linux : `sysctl`.
- Boutons « Vider le cache DNS » (barre du haut), « Renouveler le bail », « Redémarrer la carte » et fenêtre « Détails » (serveur DHCP, bail obtenu et expiration, vitesse du lien, MTU, suffixe DNS) sur chaque carte.
- Carte avec une adresse de secours 169.254.x.x (pas de réponse DHCP) : avertissement et bouton « Renouveler le bail » mis en avant.

### Corrigé
- Un message d'erreur s'affichait souvent alors que le profil était bien appliqué (par exemple un réseau 192.168.67.x) : la passerelle est créée à part (une route par défaut déjà présente n'est plus une erreur) et, si une étape signale une erreur, la configuration réelle de la carte est relue avant de conclure.
- Passage d'une carte en DHCP (Wi-Fi notamment) : une demande de bail est faite aussitôt ; la carte ne reste plus avec une adresse 169.254.x.x.
- Le champ « Nom du profil » occupait toute la fenêtre (correction du kit Rusty Suite v0.26.1).

## [0.2.6] - 2026-12-14

### Modifié
- Windows : plus aucun programme lancé (`netsh`, PowerShell, `net session`). La configuration est lue et appliquée par le fournisseur WMI NetTCPIP et l'API IP Helper (les classes qu'utilisent les commandes réseau de Windows) ; ces lancements faisaient réagir les antivirus. La fenêtre de confirmation détaille les opérations au lieu des lignes de commande.
- Chaque opération vise la carte par son index d'interface.
- Droits administrateur : test et relance par le kit (jeton du processus, fenêtre UAC native).
- Kit Rusty Suite v0.26.0.

## [0.2.5] - 2026-12-04

### Modifié
- Kit Rusty Suite v0.14.0 : la mise à jour automatique sous Linux installe le paquet .deb publié (le binaire brut n'est plus publié).

### Corrigé
- Linux : le logo du programme s'affiche dans le dock et la barre des tâches (identifiant d'application = lanceur du paquet .deb).

## [0.2.4] - 2026-12-01

### Modifié
- Kit de la suite v0.7.3 : après une mise à jour, l'ancienne version n'est restaurée qu'après trois démarrages sans fonctionnement normal (une relance rapide, par exemple en administrateur, n'est plus prise pour un échec) ; un fichier de langue illisible est signalé au lieu d'être ignoré.
- Binaire Windows signé numériquement (certificat de signature de code Certum, horodaté).

## [0.2.3] - 2026-11-30

### Modifié
- Recherche des mises à jour à chaque démarrage (et non plus une fois par jour) : une nouvelle version est proposée dès le lancement suivant (kit rusty_kit v0.7.0).

## [0.2.2] - 2026-11-30

### Modifié
- Mise à jour : animation de travail pendant le téléchargement et l'installation, fenêtre maintenue ouverte (kit rusty_kit v0.6.0).

## [0.2.1] - 2026-11-30

### Corrigé
- Kit rusty_kit v0.5.1 : un fichier de réglages illisible est sauvegardé avant d'être remplacé.
- Écriture des profils réseau atomique (aucun profil tronqué en cas de coupure) ; un profil illisible reste ignoré sans jamais être écrasé ; test de relecture d'un profil écrit par une version précédente.

## [0.2.0] - 2026-11-29

### Modifié
- Vérification des mises à jour sans API GitHub, au plus une fois par 24 h, avec un bouton « Vérifier maintenant » dans les paramètres (kit v0.5.0).

### Corrigé
- Le statut final (vert / rouge) du logo reste visible après l'application d'un profil ; l'application affiche un bandeau « en cours » puis une notification de résultat.

### Ajouté
- Type de chaque carte (Ethernet, Wi-Fi, Bluetooth, virtuelle, VPN) détecté en croisant `netdev`, `PhysicalMediaType` / `HardwareInterface` (Windows) et `/sys/class/net`, `DEVTYPE`, type NetworkManager (Linux), affiché avec une icône et un libellé.
- État réel du média (connecté / déconnecté) pour chaque carte, en plus du mode DHCP / statique IPv4 et IPv6 déjà affiché.
- Trafic en direct par carte : débit reçu / émis chaque seconde (compteurs natifs `GetIfEntry2` sous Windows, `/sys/class/net/<if>/statistics` sous Linux), mini-courbe des 60 dernières secondes ; lecture en arrière-plan, suspendue quand la fenêtre est réduite.
- Réglages « Afficher les cartes Bluetooth » (désactivé par défaut) et « Afficher les cartes virtuelles et VPN » (activé par défaut).
- Linux : une connexion Bluetooth (PAN) est modifiée sans être réactivée (`connection up` relancerait l'appairage) ; une note l'indique.

## [0.1.1] - 2026-11-29

### Modifié
- Nouvelle icône de l'application (fenêtre, exécutable Windows, SVG source dans `assets/img/logo-app.svg`).
- Kit rusty_kit passé en v0.4.0.

### Corrigé
- Après une mise à jour, la nouvelle version se relance correctement (rusty_kit v0.4.0).

## [0.1.0] - 2026-11-29

### Ajouté
- Première version : liste des cartes réseau avec leur configuration actuelle (adresse MAC,
  état, IPv4/IPv6, passerelle, DNS, DHCP ou statique).
- Profils par carte (IPv4 et IPv6, DHCP/automatique ou statique), enregistrés en TOML dans
  `rusty_netprofile-data/profiles` : création de zéro ou depuis la configuration actuelle,
  modification, duplication, suppression.
- Application d'un profil avec fenêtre de confirmation résumant les changements et les
  commandes lancées.
- Bouton « Revenir en DHCP » : IPv4, IPv6 et DNS remis en automatique.
- Validation des adresses, des préfixes (0 à 32 / 0 à 128, masque pointé accepté) et
  avertissement si la passerelle est hors du réseau de l'adresse.
- Bandeau d'avertissement et bouton « Relancer en administrateur » quand les droits
  manquent.
- Backend Windows (`netsh`) et Linux (`nmcli`) derrière le trait `NetBackend`.
- 7 langues, fenêtre des paramètres avec « À propos », mise à jour intégrée.
