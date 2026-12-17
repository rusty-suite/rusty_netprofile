//! Vérification après application : la configuration lue sur la carte correspond-elle au
//! profil demandé ? (calcul pur, testé partout)
//!
//! Une étape peut signaler une erreur alors que le résultat est bon (route par défaut déjà
//! présente, adresse reprise d'une configuration DHCP sur le même réseau, valeur appliquée
//! en double par Windows dans ses deux magasins…). C'est l'état réel qui fait foi : s'il est
//! conforme, l'application est réussie et l'erreur d'étape n'est que notée dans le journal.

use crate::model::{IpConfig, Mode, Profile};
use std::net::IpAddr;

/// Configuration IP lue sur une carte.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IfaceState {
    /// Adresses et longueurs de préfixe (IPv4 et IPv6).
    pub addresses: Vec<(IpAddr, u8)>,
    pub gateways: Vec<IpAddr>,
    pub dns: Vec<IpAddr>,
    /// Client DHCP IPv4 actif ; `None` : inconnu.
    pub dhcp4: Option<bool>,
}

/// Ce qui manque pour que l'état corresponde au profil (vide : conforme). Textes
/// techniques (journal), non traduits.
pub fn missing(state: &IfaceState, profile: &Profile) -> Vec<String> {
    let mut out = Vec::new();
    check(state, &profile.ipv4, false, &mut out);
    check(state, &profile.ipv6, true, &mut out);
    out
}

fn check(state: &IfaceState, c: &IpConfig, v6: bool, out: &mut Vec<String>) {
    let fam = if v6 { "ipv6" } else { "ipv4" };
    if c.mode == Mode::Dhcp {
        // IPv6 automatique : rien de vérifiable simplement (annonces du routeur).
        if !v6 && state.dhcp4 == Some(false) {
            out.push("ipv4 dhcp=off".into());
        }
        return;
    }
    match c.address.parse::<IpAddr>() {
        Ok(ip) if state.addresses.iter().any(|(a, p)| *a == ip && *p == c.prefix) => {}
        _ => out.push(format!("{fam} address={}/{}", c.address, c.prefix)),
    }
    if !c.gateway.is_empty() {
        match c.gateway.parse::<IpAddr>() {
            Ok(gw) if state.gateways.contains(&gw) => {}
            _ => out.push(format!("{fam} gateway={}", c.gateway)),
        }
    }
    for d in &c.dns {
        match d.parse::<IpAddr>() {
            Ok(ip) if state.dns.contains(&ip) => {}
            _ => out.push(format!("{fam} dns={d}")),
        }
    }
}

/// Adresse IPv4 automatique « APIPA » (169.254.0.0/16) : le client DHCP n'a reçu aucune
/// réponse et Windows s'est attribué une adresse de secours, inutilisable hors du lien.
pub fn is_apipa(ip: &std::net::Ipv4Addr) -> bool {
    ip.octets()[0] == 169 && ip.octets()[1] == 254
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    fn static_profile() -> Profile {
        let mut p = Profile::default();
        p.ipv4 = IpConfig { mode: Mode::Static, address: "192.168.67.20".into(), prefix: 24, gateway: "192.168.67.1".into(), dns: vec!["192.168.67.1".into(), "1.1.1.1".into()] };
        p
    }

    #[test]
    fn applied_static_profile_is_recognized() {
        // Ordre des DNS et adresses en plus (lien local IPv6) sans importance.
        let s = IfaceState { addresses: vec![(ip("fe80::1"), 64), (ip("192.168.67.20"), 24)], gateways: vec![ip("192.168.67.1")], dns: vec![ip("1.1.1.1"), ip("192.168.67.1")], dhcp4: Some(false) };
        assert!(missing(&s, &static_profile()).is_empty());
    }

    #[test]
    fn wrong_prefix_or_missing_gateway_are_reported() {
        let s = IfaceState { addresses: vec![(ip("192.168.67.20"), 16)], gateways: vec![], dns: vec![ip("192.168.67.1"), ip("1.1.1.1")], dhcp4: Some(false) };
        let m = missing(&s, &static_profile());
        assert_eq!(m, vec!["ipv4 address=192.168.67.20/24".to_string(), "ipv4 gateway=192.168.67.1".to_string()]);
    }

    #[test]
    fn dhcp_profile_needs_the_dhcp_client_on() {
        let p = Profile::default();
        assert!(missing(&IfaceState { dhcp4: Some(true), ..IfaceState::default() }, &p).is_empty());
        assert_eq!(missing(&IfaceState { dhcp4: Some(false), ..IfaceState::default() }, &p), vec!["ipv4 dhcp=off".to_string()]);
        // Inconnu : pas de conclusion négative.
        assert!(missing(&IfaceState::default(), &p).is_empty());
    }

    #[test]
    fn apipa_addresses() {
        assert!(is_apipa(&"169.254.84.21".parse().unwrap()));
        assert!(!is_apipa(&"192.168.67.20".parse().unwrap()));
    }
}
