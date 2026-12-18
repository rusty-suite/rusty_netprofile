//! Classe d'une adresse IPv4 (A, B, C, D, E) et son usage (privée, publique, locale…).
//!
//! Les classes datent d'avant le découpage libre des réseaux (CIDR) : elles restent un
//! repère courant pour lire une adresse. Seul le premier octet compte. L'usage (adresse
//! privée, de secours, de bouclage…) est ce qui sert vraiment au quotidien ; il est donné
//! à côté.

use std::net::Ipv4Addr;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    /// 0 à 127 : grands réseaux (masque /8 d'origine).
    A,
    /// 128 à 191 : réseaux moyens (/16).
    B,
    /// 192 à 223 : petits réseaux (/24), le cas des box et réseaux domestiques.
    C,
    /// 224 à 239 : multidiffusion.
    D,
    /// 240 à 255 : réservée.
    E,
}

impl Class {
    pub fn of(ip: &Ipv4Addr) -> Class {
        match ip.octets()[0] {
            0..=127 => Class::A,
            128..=191 => Class::B,
            192..=223 => Class::C,
            224..=239 => Class::D,
            _ => Class::E,
        }
    }

    pub fn letter(self) -> &'static str {
        match self {
            Class::A => "A",
            Class::B => "B",
            Class::C => "C",
            Class::D => "D",
            Class::E => "E",
        }
    }
}

/// Usage de l'adresse : clé de langue (`ipclass.*`).
pub fn usage_key(ip: &Ipv4Addr) -> &'static str {
    let o = ip.octets();
    if ip.is_loopback() {
        "ipclass.loopback"
    } else if ip.is_link_local() {
        "ipclass.apipa"
    } else if ip.is_private() {
        "ipclass.private"
    } else if o[0] == 100 && (64..=127).contains(&o[1]) {
        // 100.64.0.0/10 : partagée par les opérateurs (CGNAT).
        "ipclass.cgnat"
    } else if ip.is_multicast() {
        "ipclass.multicast"
    } else if ip.is_unspecified() || ip.is_broadcast() || o[0] >= 240 {
        "ipclass.reserved"
    } else {
        "ipclass.public"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> Ipv4Addr {
        s.parse().unwrap()
    }

    #[test]
    fn classes_follow_the_first_octet() {
        assert_eq!(Class::of(&ip("10.1.2.3")), Class::A);
        assert_eq!(Class::of(&ip("172.16.0.1")), Class::B);
        assert_eq!(Class::of(&ip("192.168.67.20")), Class::C);
        assert_eq!(Class::of(&ip("224.0.0.251")), Class::D);
        assert_eq!(Class::of(&ip("250.0.0.1")), Class::E);
        assert_eq!(Class::of(&ip("127.0.0.1")).letter(), "A");
    }

    #[test]
    fn usages() {
        assert_eq!(usage_key(&ip("192.168.67.20")), "ipclass.private");
        assert_eq!(usage_key(&ip("169.254.84.21")), "ipclass.apipa");
        assert_eq!(usage_key(&ip("100.70.1.1")), "ipclass.cgnat");
        assert_eq!(usage_key(&ip("8.8.8.8")), "ipclass.public");
        assert_eq!(usage_key(&ip("127.0.0.1")), "ipclass.loopback");
        assert_eq!(usage_key(&ip("224.0.0.251")), "ipclass.multicast");
    }
}
