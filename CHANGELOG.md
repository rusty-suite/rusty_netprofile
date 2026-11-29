# Changelog

Toutes les modifications notables de ce projet sont documentées ici.

Le format suit [Keep a Changelog](https://keepachangelog.com/fr/1.1.0/)
et le projet respecte le [Versionnage sémantique](https://semver.org/lang/fr/) :
`MAJEUR.MINEUR.CORRECTIF`, tags Git `vX.Y.Z` identiques à la version de `Cargo.toml`.

## [Non publié]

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
