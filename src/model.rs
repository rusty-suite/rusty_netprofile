//! Modèle de données : profils enregistrés et description d'une carte réseau.
//!
//! Les profils sont de simples structures sérialisables en TOML ; les adresses y sont
//! gardées sous forme de texte déjà validé (voir `validate`), ce qui rend les fichiers
//! lisibles et modifiables à la main.

use crate::kind::{AdapterKind, KindHints};
use serde::{Deserialize, Serialize};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// Mode d'adressage d'une famille (IPv4 ou IPv6).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// IPv4 : DHCP ; IPv6 : automatique (SLAAC / DHCPv6).
    #[default]
    Dhcp,
    Static,
}

/// Configuration d'une famille d'adresses. Les champs d'adresse ne servent qu'en mode
/// statique, mais sont conservés en mode DHCP pour retrouver la saisie en rebasculant.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct IpConfig {
    pub mode: Mode,
    pub address: String,
    pub prefix: u8,
    /// Vide = pas de passerelle.
    pub gateway: String,
    pub dns: Vec<String>,
}

impl IpConfig {
    pub fn default_v4() -> Self {
        Self { mode: Mode::Dhcp, address: String::new(), prefix: 24, gateway: String::new(), dns: vec![] }
    }
    pub fn default_v6() -> Self {
        Self { prefix: 64, ..Self::default_v4() }
    }
}

impl Default for IpConfig {
    fn default() -> Self {
        Self::default_v4()
    }
}

/// Profil : une carte et sa configuration IPv4 + IPv6.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub name: String,
    /// Identifiant de la carte (nom Windows « Ethernet », nom Linux « eth0 »).
    pub adapter: String,
    /// Adresse MAC de la carte, pour la retrouver si elle a été renommée.
    pub adapter_mac: String,
    pub ipv4: IpConfig,
    pub ipv6: IpConfig,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            name: String::new(),
            adapter: String::new(),
            adapter_mac: String::new(),
            ipv4: IpConfig::default_v4(),
            ipv6: IpConfig::default_v6(),
        }
    }
}

/// Une adresse avec sa longueur de préfixe.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Addr<T> {
    pub ip: T,
    pub prefix: u8,
}

/// Carte réseau telle que lue sur le système.
#[derive(Clone, Debug, Default)]
pub struct Adapter {
    /// Identifiant pour les commandes (nom convivial Windows, nom d'interface Linux).
    pub id: String,
    pub description: String,
    pub mac: String,
    pub up: bool,
    /// État du média (câble branché, Wi-Fi associé, Bluetooth connecté) ; `None` si le
    /// système ne le dit pas (on se rabat alors sur `up`).
    pub connected: Option<bool>,
    pub kind: AdapterKind,
    /// Indices de détection du type (remplis par `netdev` et le backend).
    pub hints: KindHints,
    /// Index d'interface du système et nom d'interface du noyau, pour lire les compteurs.
    pub index: u32,
    pub if_name: String,
    pub ipv4: Vec<Addr<Ipv4Addr>>,
    pub ipv6: Vec<Addr<Ipv6Addr>>,
    pub gateways: Vec<IpAddr>,
    pub dns: Vec<IpAddr>,
    /// `None` : information indisponible.
    pub dhcp4: Option<bool>,
    pub dhcp6: Option<bool>,
    /// Routage IPv4 activé sur la carte (page « Routes ») ; `None` : inconnu.
    pub forwarding: Option<bool>,
    /// Connexion NetworkManager (Linux) ; inutilisée sous Windows.
    pub connection: Option<String>,
}

/// `true` pour une adresse IPv6 de lien local (fe80::/10), jamais configurée à la main.
pub fn is_link_local_v6(ip: &Ipv6Addr) -> bool {
    ip.segments()[0] & 0xffc0 == 0xfe80
}

impl Adapter {
    /// Carte connectée : état du média si connu, sinon état administratif.
    pub fn is_connected(&self) -> bool {
        self.connected.unwrap_or(self.up)
    }

    /// Adresses IPv6 « utiles » (hors lien local).
    pub fn global_v6(&self) -> impl Iterator<Item = &Addr<Ipv6Addr>> {
        self.ipv6.iter().filter(|a| !is_link_local_v6(&a.ip))
    }

    /// Profil reflétant la configuration actuelle de la carte (point de départ d'une
    /// création « depuis la configuration actuelle »).
    pub fn to_profile(&self, name: String) -> Profile {
        let mut p = Profile { name, adapter: self.id.clone(), adapter_mac: self.mac.clone(), ..Profile::default() };
        let is_v4 = |g: &&IpAddr| g.is_ipv4();
        if let Some(a) = self.ipv4.iter().find(|a| !a.ip.is_link_local()) {
            // Sans information DHCP on suppose statique : c'est le cas le plus utile à copier.
            p.ipv4.mode = if self.dhcp4 == Some(true) { Mode::Dhcp } else { Mode::Static };
            p.ipv4.address = a.ip.to_string();
            p.ipv4.prefix = a.prefix;
        }
        p.ipv4.gateway = self.gateways.iter().find(is_v4).map(|g| g.to_string()).unwrap_or_default();
        p.ipv4.dns = self.dns.iter().filter(is_v4).map(|d| d.to_string()).collect();
        if let Some(a) = self.global_v6().next() {
            p.ipv6.mode = if self.dhcp6 == Some(false) { Mode::Static } else { Mode::Dhcp };
            p.ipv6.address = a.ip.to_string();
            p.ipv6.prefix = a.prefix;
        }
        p.ipv6.gateway = self.gateways.iter().find(|g| g.is_ipv6()).map(|g| g.to_string()).unwrap_or_default();
        p.ipv6.dns = self.dns.iter().filter(|d| d.is_ipv6()).map(|d| d.to_string()).collect();
        p
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_roundtrips_through_toml() {
        let mut p = Profile { name: "Bureau".into(), adapter: "Ethernet".into(), ..Profile::default() };
        p.ipv4 = IpConfig { mode: Mode::Static, address: "192.168.1.10".into(), prefix: 24, gateway: "192.168.1.1".into(), dns: vec!["1.1.1.1".into()] };
        let text = toml::to_string_pretty(&p).unwrap();
        assert_eq!(toml::from_str::<Profile>(&text).unwrap(), p);
    }

    #[test]
    fn missing_fields_fall_back_to_defaults() {
        let p: Profile = toml::from_str("name = \"x\"").unwrap();
        assert_eq!(p.ipv4.mode, Mode::Dhcp);
        assert_eq!(p.ipv6.prefix, 64);
    }

    #[test]
    fn to_profile_skips_link_local_and_splits_families() {
        let a = Adapter {
            id: "eth0".into(),
            ipv4: vec![Addr { ip: "192.168.1.5".parse().unwrap(), prefix: 24 }],
            ipv6: vec![Addr { ip: "fe80::1".parse().unwrap(), prefix: 64 }],
            gateways: vec!["192.168.1.1".parse().unwrap()],
            dns: vec!["9.9.9.9".parse().unwrap(), "2620:fe::fe".parse().unwrap()],
            dhcp4: Some(false),
            ..Adapter::default()
        };
        let p = a.to_profile("copie".into());
        assert_eq!(p.ipv4.mode, Mode::Static);
        assert_eq!(p.ipv4.gateway, "192.168.1.1");
        assert_eq!(p.ipv4.dns, vec!["9.9.9.9"]);
        assert_eq!(p.ipv6.dns, vec!["2620:fe::fe"]);
        assert_eq!(p.ipv6.mode, Mode::Dhcp);
        assert!(p.ipv6.address.is_empty());
    }
}
