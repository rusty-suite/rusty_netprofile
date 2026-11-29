//! Validation et analyse des adresses saisies (uniquement `std::net`, aucun appel système).
//!
//! Tout ce qui est refusé ici n'atteint jamais le système : les commandes ne sont
//! construites qu'à partir de valeurs déjà validées.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

pub fn parse_ipv4(s: &str) -> Option<Ipv4Addr> {
    s.trim().parse().ok()
}

pub fn parse_ipv6(s: &str) -> Option<Ipv6Addr> {
    s.trim().parse().ok()
}

/// Adresse IPv4 utilisable comme adresse de carte : ni nulle, ni de bouclage, ni
/// multicast, ni de diffusion.
pub fn usable_v4(ip: &Ipv4Addr) -> bool {
    !(ip.is_unspecified() || ip.is_loopback() || ip.is_multicast() || ip.is_broadcast())
}

/// Adresse IPv6 utilisable comme adresse de carte.
pub fn usable_v6(ip: &Ipv6Addr) -> bool {
    !(ip.is_unspecified() || ip.is_loopback() || ip.is_multicast())
}

/// Préfixe IPv4 : « 24 », « /24 » ou masque pointé contigu (« 255.255.255.0 »).
/// Le masque doit être une suite de 1 puis de 0, sinon il est refusé.
pub fn parse_prefix_v4(s: &str) -> Option<u8> {
    let s = s.trim();
    if s.contains('.') {
        let bits = u32::from(s.parse::<Ipv4Addr>().ok()?);
        // Un masque contigu a un complément de la forme 2^n - 1.
        let host = !bits;
        return (host & host.wrapping_add(1) == 0).then(|| bits.count_ones() as u8);
    }
    let n: u8 = s.trim_start_matches('/').parse().ok()?;
    (n <= 32).then_some(n)
}

/// Préfixe IPv6 : 0 à 128, avec ou sans « / ».
pub fn parse_prefix_v6(s: &str) -> Option<u8> {
    let n: u8 = s.trim().trim_start_matches('/').parse().ok()?;
    (n <= 128).then_some(n)
}

/// Masque pointé d'un préfixe IPv4 (pour `netsh`, qui attend un masque).
pub fn prefix_to_mask(prefix: u8) -> Ipv4Addr {
    let prefix = u32::from(prefix.min(32));
    Ipv4Addr::from(if prefix == 0 { 0 } else { u32::MAX << (32 - prefix) })
}

/// La passerelle appartient-elle au même réseau que l'adresse ?
pub fn gateway_in_subnet_v4(addr: Ipv4Addr, prefix: u8, gw: Ipv4Addr) -> bool {
    let mask = u32::from(prefix_to_mask(prefix));
    u32::from(addr) & mask == u32::from(gw) & mask
}

/// Idem en IPv6. Une passerelle de lien local (fe80::/10) est normale en IPv6 : elle
/// n'est jamais signalée.
pub fn gateway_in_subnet_v6(addr: Ipv6Addr, prefix: u8, gw: Ipv6Addr) -> bool {
    if crate::model::is_link_local_v6(&gw) {
        return true;
    }
    let prefix = u32::from(prefix.min(128));
    let mask = if prefix == 0 { 0 } else { u128::MAX << (128 - prefix) };
    u128::from(addr) & mask == u128::from(gw) & mask
}

/// Découpe une liste de serveurs DNS saisie (virgules, points-virgules, espaces ou
/// retours à la ligne) ; les éléments vides sont ignorés.
pub fn split_list(s: &str) -> Vec<String> {
    s.split(|c: char| c == ',' || c == ';' || c.is_whitespace()).filter(|x| !x.is_empty()).map(str::to_owned).collect()
}

/// Adresse DNS de la famille demandée (`v6` = IPv6).
pub fn parse_dns(s: &str, v6: bool) -> Option<IpAddr> {
    let ip: IpAddr = s.trim().parse().ok()?;
    (ip.is_ipv6() == v6 && !ip.is_unspecified() && !ip.is_multicast()).then_some(ip)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ipv4_parsing() {
        assert!(parse_ipv4(" 192.168.1.10 ").is_some());
        assert!(parse_ipv4("256.1.1.1").is_none());
        assert!(parse_ipv4("1.2.3").is_none());
        assert!(parse_ipv4("::1").is_none());
    }

    #[test]
    fn prefix_v4_accepts_length_and_mask() {
        assert_eq!(parse_prefix_v4("24"), Some(24));
        assert_eq!(parse_prefix_v4("/8"), Some(8));
        assert_eq!(parse_prefix_v4("0"), Some(0));
        assert_eq!(parse_prefix_v4("255.255.255.0"), Some(24));
        assert_eq!(parse_prefix_v4("255.255.255.255"), Some(32));
        assert_eq!(parse_prefix_v4("0.0.0.0"), Some(0));
        assert_eq!(parse_prefix_v4("33"), None);
        assert_eq!(parse_prefix_v4("255.0.255.0"), None);
        assert_eq!(parse_prefix_v4("abc"), None);
        assert_eq!(parse_prefix_v4(""), None);
    }

    #[test]
    fn prefix_v6_range() {
        assert_eq!(parse_prefix_v6("64"), Some(64));
        assert_eq!(parse_prefix_v6("/128"), Some(128));
        assert_eq!(parse_prefix_v6("129"), None);
        assert_eq!(parse_prefix_v6("-1"), None);
    }

    #[test]
    fn mask_from_prefix() {
        assert_eq!(prefix_to_mask(24).to_string(), "255.255.255.0");
        assert_eq!(prefix_to_mask(0).to_string(), "0.0.0.0");
        assert_eq!(prefix_to_mask(32).to_string(), "255.255.255.255");
        assert_eq!(prefix_to_mask(19).to_string(), "255.255.224.0");
    }

    #[test]
    fn gateway_subnet_checks() {
        let a: Ipv4Addr = "192.168.1.10".parse().unwrap();
        assert!(gateway_in_subnet_v4(a, 24, "192.168.1.1".parse().unwrap()));
        assert!(!gateway_in_subnet_v4(a, 24, "192.168.2.1".parse().unwrap()));
        assert!(gateway_in_subnet_v4(a, 16, "192.168.2.1".parse().unwrap()));
        let a6: Ipv6Addr = "2001:db8::10".parse().unwrap();
        assert!(gateway_in_subnet_v6(a6, 64, "2001:db8::1".parse().unwrap()));
        assert!(!gateway_in_subnet_v6(a6, 64, "2001:db9::1".parse().unwrap()));
        assert!(gateway_in_subnet_v6(a6, 64, "fe80::1".parse().unwrap()));
    }

    #[test]
    fn unusable_addresses() {
        assert!(!usable_v4(&"0.0.0.0".parse().unwrap()));
        assert!(!usable_v4(&"127.0.0.1".parse().unwrap()));
        assert!(!usable_v4(&"224.0.0.1".parse().unwrap()));
        assert!(usable_v4(&"10.0.0.2".parse().unwrap()));
        assert!(!usable_v6(&"::1".parse().unwrap()));
        assert!(usable_v6(&"2001:db8::2".parse().unwrap()));
    }

    #[test]
    fn dns_list() {
        assert_eq!(split_list("1.1.1.1, 8.8.8.8;9.9.9.9\n"), vec!["1.1.1.1", "8.8.8.8", "9.9.9.9"]);
        assert!(parse_dns("1.1.1.1", false).is_some());
        assert!(parse_dns("1.1.1.1", true).is_none());
        assert!(parse_dns("2606:4700::1111", true).is_some());
        assert!(parse_dns("0.0.0.0", false).is_none());
    }
}
