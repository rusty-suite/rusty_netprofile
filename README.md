# Rusty NetProfile

Enregistrez la configuration réseau de chaque carte sous forme de **profils** et
appliquez-les en un clic : IPv4 et IPv6, DHCP ou adresse statique, passerelle, DNS.
Fait partie de la **Rusty Suite**.

## Fonctionnalités

- **Cartes** : liste des cartes réseau avec leur configuration actuelle (nom, adresse MAC,
  état, adresses IPv4/IPv6, passerelle, DNS, DHCP ou statique).
- **Profils** : une carte + une configuration IPv4 (DHCP ou statique : adresse, préfixe ou
  masque, passerelle, DNS) + une configuration IPv6 (automatique SLAAC/DHCPv6 ou statique :
  adresse, préfixe, passerelle, DNS). Création de zéro ou depuis la configuration actuelle
  d'une carte, modification, duplication, suppression.
- **Application** : une fenêtre de confirmation résume les changements (et les commandes
  qui seront lancées) avant toute modification du système.
- **Revenir en DHCP** : remet IPv4, IPv6 et DNS d'une carte en automatique et libère la
  configuration statique.
- **Validation** : adresses vérifiées (IPv4/IPv6), préfixe 0 à 32 (ou masque pointé) et
  0 à 128, avertissement si la passerelle n'est pas dans le réseau de l'adresse.
- 7 langues (EN, FR, DE, IT, CH-fr, CH-de, CH-it), interface Rusty Suite, mise à jour
  intégrée avec contrôle SHA-256 et retour arrière automatique.
- **Portable** : un seul exécutable ; les profils (fichiers TOML, un par profil) et les
  réglages sont dans `rusty_netprofile-data` à côté de lui.

- **Routes** : relier deux cartes en les tirant l'une vers l'autre active le routage entre
  leurs réseaux (ce PC fait passer le trafic de l'un à l'autre). Liens en arcs de couleur
  qui ne se croisent pas, survol éclairé, sélection avec effet néon.
- **Outils** : vider le cache DNS, renouveler le bail DHCP, redémarrer une carte, et fenêtre
  « Détails » (serveur DHCP, bail, vitesse du lien, MTU, suffixe DNS).

## Prérequis

- Appliquer une configuration demande les **droits administrateur** (Windows) ou **root**
  (Linux). Le programme démarre sans ces droits, affiche un bandeau d'avertissement et
  propose de se relancer avec (« Relancer en administrateur »). La lecture des cartes et
  l'édition des profils fonctionnent sans.
- **Windows** : rien à installer. L'application lit et applique la configuration par les API de Windows (WMI NetTCPIP, IP Helper), sans lancer `netsh` ni PowerShell.
- **Linux** : NetworkManager et `nmcli`. La connexion active de la carte est modifiée
  (persistante) puis réactivée.

## Profils

Chaque profil est un fichier `profiles/<nom>.toml` dans le dossier de données :

```toml
name = "Bureau"
adapter = "Ethernet"
adapter_mac = "AA:BB:CC:00:00:01"

[ipv4]
mode = "static"
address = "192.168.1.10"
prefix = 24
gateway = "192.168.1.1"
dns = ["1.1.1.1", "8.8.8.8"]

[ipv6]
mode = "dhcp"
```

Si une carte est renommée par le système, le profil la retrouve grâce à son adresse MAC.

## Autres plateformes

L'accès au système est isolé derrière le trait `NetBackend` (`src/backend/`) : une
nouvelle plateforme se résume à un fichier et une ligne dans `backend::current()`.

## Licence

GNU GPL v3 ou ultérieure.
