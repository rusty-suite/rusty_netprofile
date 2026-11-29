//! Formulaire d'édition d'un profil : saisie sous forme de texte, conversion validée
//! vers un `Profile`. La logique est ici (et non dans l'interface) pour être testable.

use crate::model::{IpConfig, Mode, Profile};
use crate::validate as v;

/// Champ fautif (pour afficher le message au bon endroit).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Name,
    Adapter,
    V4Address,
    V4Prefix,
    V4Gateway,
    V4Dns,
    V6Address,
    V6Prefix,
    V6Gateway,
    V6Dns,
}

/// Nature du problème ; `key()` donne la clé de langue du message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Required,
    InvalidAddress,
    InvalidPrefix,
    InvalidDns,
    /// Avertissement (non bloquant) : passerelle hors du réseau de l'adresse.
    GatewayOutside,
}

impl Kind {
    pub fn key(self) -> &'static str {
        match self {
            Kind::Required => "validate.required",
            Kind::InvalidAddress => "validate.invalid_address",
            Kind::InvalidPrefix => "validate.invalid_prefix",
            Kind::InvalidDns => "validate.invalid_dns",
            Kind::GatewayOutside => "validate.gateway_outside",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Issue {
    pub field: Field,
    pub kind: Kind,
}

/// Saisie d'une famille d'adresses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IpForm {
    pub mode: Mode,
    pub address: String,
    pub prefix: String,
    pub gateway: String,
    /// Adresses séparées par des virgules, points-virgules ou espaces.
    pub dns: String,
}

impl IpForm {
    pub fn from_config(c: &IpConfig) -> Self {
        Self { mode: c.mode, address: c.address.clone(), prefix: c.prefix.to_string(), gateway: c.gateway.clone(), dns: c.dns.join(", ") }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileForm {
    pub name: String,
    pub adapter: String,
    pub adapter_mac: String,
    pub ipv4: IpForm,
    pub ipv6: IpForm,
}

/// Résultat d'une validation : profil prêt à enregistrer, et avertissements éventuels.
#[derive(Debug)]
pub struct Built {
    pub profile: Profile,
    pub warnings: Vec<Issue>,
}

impl ProfileForm {
    pub fn from_profile(p: &Profile) -> Self {
        Self {
            name: p.name.clone(),
            adapter: p.adapter.clone(),
            adapter_mac: p.adapter_mac.clone(),
            ipv4: IpForm::from_config(&p.ipv4),
            ipv6: IpForm::from_config(&p.ipv6),
        }
    }

    /// Valide la saisie. `Err` : erreurs bloquantes. `Ok` : profil et avertissements.
    pub fn build(&self) -> Result<Built, Vec<Issue>> {
        let mut errors = vec![];
        let mut warnings = vec![];
        let name = self.name.trim().to_owned();
        if name.is_empty() {
            errors.push(Issue { field: Field::Name, kind: Kind::Required });
        }
        if self.adapter.trim().is_empty() {
            errors.push(Issue { field: Field::Adapter, kind: Kind::Required });
        }
        let ipv4 = build_family(&self.ipv4, false, &mut errors, &mut warnings);
        let ipv6 = build_family(&self.ipv6, true, &mut errors, &mut warnings);
        if !errors.is_empty() {
            return Err(errors);
        }
        let profile = Profile { name, adapter: self.adapter.trim().to_owned(), adapter_mac: self.adapter_mac.clone(), ipv4, ipv6 };
        Ok(Built { profile, warnings })
    }
}

/// Valide une famille. En DHCP/automatique, la saisie est gardée telle quelle sans être
/// contrôlée : elle ne sera pas appliquée, mais on la retrouve si on rebascule en statique.
fn build_family(f: &IpForm, v6: bool, errors: &mut Vec<Issue>, warnings: &mut Vec<Issue>) -> IpConfig {
    let (fa, fp, fg, fd) = if v6 {
        (Field::V6Address, Field::V6Prefix, Field::V6Gateway, Field::V6Dns)
    } else {
        (Field::V4Address, Field::V4Prefix, Field::V4Gateway, Field::V4Dns)
    };
    let prefix = if v6 { v::parse_prefix_v6(&f.prefix) } else { v::parse_prefix_v4(&f.prefix) };
    let mut cfg = if v6 { IpConfig::default_v6() } else { IpConfig::default_v4() };
    cfg.mode = f.mode;
    cfg.address = f.address.trim().to_owned();
    cfg.gateway = f.gateway.trim().to_owned();
    cfg.dns = v::split_list(&f.dns);
    if let Some(p) = prefix {
        cfg.prefix = p;
    }
    if f.mode == Mode::Dhcp {
        return cfg;
    }

    // Adresse : obligatoire en statique.
    let addr_ok = if cfg.address.is_empty() {
        errors.push(Issue { field: fa, kind: Kind::Required });
        false
    } else {
        let ok = if v6 { v::parse_ipv6(&cfg.address).is_some_and(|a| v::usable_v6(&a)) } else { v::parse_ipv4(&cfg.address).is_some_and(|a| v::usable_v4(&a)) };
        if !ok {
            errors.push(Issue { field: fa, kind: Kind::InvalidAddress });
        }
        ok
    };
    // Préfixe illisible : refusé (pas de repli silencieux sur la valeur par défaut).
    if prefix.is_none() {
        errors.push(Issue { field: fp, kind: Kind::InvalidPrefix });
    }
    // Passerelle : facultative ; hors sous-réseau = simple avertissement.
    if !cfg.gateway.is_empty() {
        let (valid, inside) = match (v6, addr_ok && prefix.is_some()) {
            (false, check) => match v::parse_ipv4(&cfg.gateway) {
                None => (false, true),
                Some(gw) => (true, !check || v::gateway_in_subnet_v4(v::parse_ipv4(&cfg.address).unwrap(), cfg.prefix, gw)),
            },
            (true, check) => match v::parse_ipv6(&cfg.gateway) {
                None => (false, true),
                Some(gw) => (true, !check || v::gateway_in_subnet_v6(v::parse_ipv6(&cfg.address).unwrap(), cfg.prefix, gw)),
            },
        };
        if !valid {
            errors.push(Issue { field: fg, kind: Kind::InvalidAddress });
        } else if !inside {
            warnings.push(Issue { field: fg, kind: Kind::GatewayOutside });
        }
    }
    if cfg.dns.iter().any(|d| v::parse_dns(d, v6).is_none()) {
        errors.push(Issue { field: fd, kind: Kind::InvalidDns });
    }
    cfg
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> ProfileForm {
        let mut f = ProfileForm::from_profile(&Profile::default());
        f.name = "Test".into();
        f.adapter = "Ethernet".into();
        f
    }

    #[test]
    fn dhcp_profile_needs_only_name_and_adapter() {
        assert!(base().build().is_ok());
        let mut f = base();
        f.name = "  ".into();
        f.adapter.clear();
        let e = f.build().unwrap_err();
        assert!(e.contains(&Issue { field: Field::Name, kind: Kind::Required }));
        assert!(e.contains(&Issue { field: Field::Adapter, kind: Kind::Required }));
    }

    #[test]
    fn static_v4_is_validated() {
        let mut f = base();
        f.ipv4 = IpForm { mode: Mode::Static, address: "192.168.1.10".into(), prefix: "255.255.255.0".into(), gateway: "192.168.1.1".into(), dns: "1.1.1.1, 8.8.8.8".into() };
        let b = f.build().unwrap();
        assert_eq!(b.profile.ipv4.prefix, 24);
        assert_eq!(b.profile.ipv4.dns, vec!["1.1.1.1", "8.8.8.8"]);
        assert!(b.warnings.is_empty());
    }

    #[test]
    fn static_v4_reports_every_error() {
        let mut f = base();
        f.ipv4 = IpForm { mode: Mode::Static, address: "300.1.1.1".into(), prefix: "40".into(), gateway: "x".into(), dns: "1.1.1.1 ::1".into() };
        let e = f.build().unwrap_err();
        for field in [Field::V4Address, Field::V4Prefix, Field::V4Gateway, Field::V4Dns] {
            assert!(e.iter().any(|i| i.field == field), "{field:?}");
        }
    }

    #[test]
    fn gateway_outside_subnet_is_only_a_warning() {
        let mut f = base();
        f.ipv4 = IpForm { mode: Mode::Static, address: "192.168.1.10".into(), prefix: "24".into(), gateway: "10.0.0.1".into(), dns: String::new() };
        let b = f.build().unwrap();
        assert_eq!(b.warnings, vec![Issue { field: Field::V4Gateway, kind: Kind::GatewayOutside }]);
    }

    #[test]
    fn static_v6_is_validated() {
        let mut f = base();
        f.ipv6 = IpForm { mode: Mode::Static, address: "2001:db8::10".into(), prefix: "64".into(), gateway: "fe80::1".into(), dns: "2606:4700::1111".into() };
        assert!(f.build().unwrap().warnings.is_empty());
        f.ipv6.prefix = "129".into();
        assert!(f.build().is_err());
        f.ipv6.prefix = "64".into();
        f.ipv6.address = "192.168.1.1".into();
        assert!(f.build().is_err());
    }

    #[test]
    fn static_requires_an_address() {
        let mut f = base();
        f.ipv4.mode = Mode::Static;
        assert!(f.build().unwrap_err().contains(&Issue { field: Field::V4Address, kind: Kind::Required }));
    }

    #[test]
    fn dhcp_mode_ignores_bad_leftovers() {
        let mut f = base();
        f.ipv4.address = "garbage".into();
        assert!(f.build().is_ok());
    }
}
