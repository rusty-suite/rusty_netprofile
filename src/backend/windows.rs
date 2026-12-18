//! Backend Windows : plan d'opérations natives (fournisseur WMI NetTCPIP et API IP
//! Helper, exécutées par `win_native`), sans lancer `netsh` ni PowerShell.
//!
//! Le plan est pur et testé partout ; seule son exécution dépend de Windows. Chaque
//! opération vise la carte par son index d'interface, pas par son nom : aucun texte de
//! l'utilisateur ne sert à construire une commande ou une requête.

use super::{check_name, Details, Extra, NetBackend, PlanError, Step};
use crate::model::{Adapter, IpConfig, Mode, Profile};
use std::net::IpAddr;

pub struct Native;

/// Famille d'adresses visée par une opération.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    V4,
    V6,
}

impl Family {
    fn label(self) -> &'static str {
        match self {
            Family::V4 => "ipv4",
            Family::V6 => "ipv6",
        }
    }
}

/// Opération native sur une carte.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op {
    /// Supprime les adresses manuelles et les routes par défaut fixes (configuration
    /// fixe précédente) ; ce qui a été appris automatiquement reste.
    ClearStatic(Family),
    /// Active ou coupe le client DHCP IPv4.
    Dhcp4(bool),
    /// Réactive la découverte de routeur IPv6 (configuration automatique).
    RouterDiscovery6,
    /// Adresse fixe, avec sa passerelle éventuelle.
    Address { family: Family, address: String, prefix: u8, gateway: Option<String> },
    /// Serveurs DNS fixes ; liste vide = DNS reçus automatiquement.
    Dns { family: Family, servers: Vec<String> },
    /// Nouvelle demande de bail DHCP IPv4 (après libération si `release`). Sans elle,
    /// une carte repassée en DHCP peut garder une adresse de secours 169.254.x.x.
    RenewDhcp4 { release: bool },
    /// Vide le cache DNS du système (pas propre à une carte).
    FlushDns,
    /// Désactive puis réactive la carte (comme dans les connexions réseau de Windows).
    Restart,
    /// Routage IP de la carte (`MSFT_NetIPInterface.Forwarding`, comme
    /// `Set-NetIPInterface -Forwarding`).
    Forwarding { family: Family, on: bool },
    /// Nouveau nom de la connexion (`MSFT_NetAdapter.Rename`, comme `Rename-NetAdapter`) ;
    /// passé en paramètre de méthode, jamais dans une requête.
    Rename(String),
}

/// Index « système » d'une étape qui ne vise aucune carte (cache DNS).
const NO_ADAPTER: u32 = 0;

/// Étape Windows : carte visée (index, nom pour l'affichage) et opération.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WinStep {
    pub index: u32,
    pub alias: String,
    pub op: Op,
    /// Un échec n'interrompt pas la suite.
    pub optional: bool,
}

impl WinStep {
    /// Ligne technique de la fenêtre de confirmation (non traduite, comme une commande).
    pub fn line(&self) -> String {
        let what = match &self.op {
            Op::ClearStatic(f) => format!("{} clear-static", f.label()),
            Op::Dhcp4(on) => format!("ipv4 dhcp={}", if *on { "on" } else { "off" }),
            Op::RouterDiscovery6 => "ipv6 router-discovery=on".to_owned(),
            Op::Address { family, address, prefix, gateway } => {
                let gw = gateway.as_deref().map(|g| format!(" gateway={g}")).unwrap_or_default();
                format!("{} address={address}/{prefix}{gw}", family.label())
            }
            Op::Dns { family, servers } if servers.is_empty() => format!("{} dns=auto", family.label()),
            Op::Dns { family, servers } => format!("{} dns={}", family.label(), servers.join(",")),
            Op::RenewDhcp4 { release: false } => "ipv4 dhcp-renew".to_owned(),
            Op::RenewDhcp4 { release: true } => "ipv4 dhcp-release-renew".to_owned(),
            Op::FlushDns => "dns flush-cache".to_owned(),
            Op::Restart => "adapter disable+enable".to_owned(),
            Op::Forwarding { family, on } => format!("{} forwarding={}", family.label(), if *on { "on" } else { "off" }),
            Op::Rename(name) => format!("adapter rename=\"{name}\""),
        };
        format!("[{}] {what}", self.alias)
    }
}

/// Famille (4 ou 6) d'après le texte lu : « IPv4 », « 2 », « IPv6 », « 23 ».
fn family(s: &str) -> Option<u8> {
    match s.trim() {
        "IPv4" | "2" => Some(4),
        "IPv6" | "23" => Some(6),
        _ => None,
    }
}

/// Analyse les lignes de lecture (`win_native::read_lines`) : `I` (DHCP), `D` (DNS),
/// `G` (passerelle) et `A` (état du média, type physique, matériel réel), champs séparés
/// par des tabulations. Pur : testé sur toutes les plateformes.
pub fn parse_extras(text: &str) -> Vec<Extra> {
    let mut out: Vec<Extra> = vec![];
    for line in text.lines() {
        let f: Vec<&str> = line.trim_end_matches('\r').split('\t').collect();
        if f.len() < 4 || f[1].is_empty() {
            continue;
        }
        let idx = match out.iter().position(|x| x.id == f[1]) {
            Some(i) => i,
            None => {
                out.push(Extra { id: f[1].to_owned(), ..Extra::default() });
                out.len() - 1
            }
        };
        let x = &mut out[idx];
        match f[0] {
            "I" => {
                let dhcp = matches!(f[3].trim(), "Enabled" | "1" | "True");
                // Cinquième champ (facultatif) : routage de l'interface.
                let forwarding = f.get(4).map(|v| matches!(v.trim(), "Enabled" | "1" | "True")).filter(|_| f.get(4).is_some_and(|v| !v.trim().is_empty()));
                match family(f[2]) {
                    Some(4) => {
                        x.dhcp4 = Some(dhcp);
                        x.forwarding = forwarding;
                    }
                    Some(6) => x.dhcp6 = Some(dhcp),
                    _ => {}
                }
            }
            "D" => x.dns.extend(f[3].split(',').filter_map(|d| d.trim().parse::<IpAddr>().ok())),
            // La famille d'une route se déduit de la passerelle elle-même.
            "G" => {
                if let Ok(ip) = f[3].trim().parse::<IpAddr>() {
                    if !ip.is_unspecified() {
                        x.gateways.push(ip);
                    }
                }
            }
            // Champs : état du média, `PhysicalMediaType`, `HardwareInterface`.
            "A" => {
                x.connected = match f[2].trim() {
                    "Connected" | "1" => Some(true),
                    "Disconnected" | "2" => Some(false),
                    _ => None,
                };
                let media = f[3].trim();
                if !media.is_empty() && media != "Unspecified" {
                    x.hints.media = Some(media.to_owned());
                }
                x.hints.hardware = f.get(4).and_then(|h| match h.trim() {
                    "True" => Some(true),
                    "False" => Some(false),
                    _ => None,
                });
            }
            _ => {}
        }
    }
    out
}

fn steps(adapter: &Adapter, ops: Vec<(Op, bool)>) -> Vec<Step> {
    ops.into_iter().map(|(op, optional)| Step::Windows(WinStep { index: adapter.index, alias: adapter.id.clone(), op, optional })).collect()
}

/// Serveurs DNS d'une configuration fixe (liste vide en DHCP : DNS automatiques).
fn dns(family: Family, c: &IpConfig) -> Op {
    Op::Dns { family, servers: if c.mode == Mode::Dhcp { vec![] } else { c.dns.clone() } }
}

fn gateway(c: &IpConfig) -> Option<String> {
    Some(c.gateway.clone()).filter(|g| !g.is_empty())
}

fn plan_v4(c: &IpConfig) -> Vec<(Op, bool)> {
    let mut ops = vec![(Op::ClearStatic(Family::V4), false)];
    if c.mode == Mode::Dhcp {
        ops.push((Op::Dhcp4(true), false));
    } else {
        ops.push((Op::Dhcp4(false), false));
        ops.push((Op::Address { family: Family::V4, address: c.address.clone(), prefix: c.prefix, gateway: gateway(c) }, false));
    }
    ops.push((dns(Family::V4, c), false));
    // DHCP : demande de bail immédiate (facultative : sans serveur DHCP joignable, la
    // configuration reste appliquée et Windows réessaiera de lui-même).
    if c.mode == Mode::Dhcp {
        ops.push((Op::RenewDhcp4 { release: false }, true));
    }
    ops
}

fn plan_v6(c: &IpConfig) -> Vec<(Op, bool)> {
    // Facultatif : une carte sans IPv6 (pile désactivée) ne bloque pas la partie IPv4.
    let mut ops = vec![(Op::ClearStatic(Family::V6), true)];
    if c.mode == Mode::Dhcp {
        ops.push((Op::RouterDiscovery6, true));
    } else {
        ops.push((Op::Address { family: Family::V6, address: c.address.clone(), prefix: c.prefix, gateway: gateway(c) }, false));
    }
    ops.push((dns(Family::V6, c), c.mode == Mode::Dhcp));
    ops
}

impl NetBackend for Native {
    fn name(&self) -> &'static str {
        "Windows IP Helper / WMI"
    }

    fn read_extras(&self) -> Vec<Extra> {
        #[cfg(windows)]
        {
            parse_extras(&super::win_native::read_lines())
        }
        #[cfg(not(windows))]
        {
            vec![]
        }
    }

    fn plan_apply(&self, adapter: &Adapter, profile: &Profile) -> Result<Vec<Step>, PlanError> {
        check_name(&adapter.id)?;
        let mut ops = plan_v4(&profile.ipv4);
        ops.extend(plan_v6(&profile.ipv6));
        Ok(steps(adapter, ops))
    }

    fn plan_reset_dhcp(&self, adapter: &Adapter) -> Result<Vec<Step>, PlanError> {
        self.plan_apply(adapter, &Profile::default())
    }

    fn plan_renew(&self, adapter: &Adapter) -> Result<Vec<Step>, PlanError> {
        check_name(&adapter.id)?;
        Ok(steps(adapter, vec![(Op::RenewDhcp4 { release: true }, false)]))
    }

    fn plan_restart(&self, adapter: &Adapter) -> Result<Vec<Step>, PlanError> {
        check_name(&adapter.id)?;
        Ok(steps(adapter, vec![(Op::Restart, false)]))
    }

    fn plan_forwarding(&self, adapter: &Adapter, on: bool) -> Result<Vec<Step>, PlanError> {
        check_name(&adapter.id)?;
        // IPv6 facultatif : une carte sans IPv6 route quand même en IPv4.
        Ok(steps(adapter, vec![(Op::Forwarding { family: Family::V4, on }, false), (Op::Forwarding { family: Family::V6, on }, true)]))
    }

    fn plan_rename(&self, adapter: &Adapter, name: &str) -> Result<Vec<Step>, PlanError> {
        check_name(&adapter.id)?;
        check_name(name)?;
        Ok(steps(adapter, vec![(Op::Rename(name.to_owned()), false)]))
    }

    fn rename_changes_id(&self) -> bool {
        true
    }

    fn plan_flush_dns(&self) -> Vec<Step> {
        vec![Step::Windows(WinStep { index: NO_ADAPTER, alias: "DNS".into(), op: Op::FlushDns, optional: false })]
    }

    fn read_state(&self, adapter: &Adapter) -> Option<super::state::IfaceState> {
        #[cfg(windows)]
        {
            super::win_native::read_state(adapter.index)
        }
        #[cfg(not(windows))]
        {
            let _ = adapter;
            None
        }
    }

    fn details(&self, adapter: &Adapter) -> Details {
        #[cfg(windows)]
        {
            super::win_native::details(adapter.index)
        }
        #[cfg(not(windows))]
        {
            let _ = adapter;
            Details::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adapter() -> Adapter {
        Adapter { id: "Ethernet 2".into(), index: 7, ..Adapter::default() }
    }

    fn static_profile() -> Profile {
        let mut p = Profile { name: "x".into(), adapter: "Ethernet 2".into(), ..Profile::default() };
        p.ipv4 = IpConfig { mode: Mode::Static, address: "192.168.1.10".into(), prefix: 24, gateway: "192.168.1.1".into(), dns: vec!["1.1.1.1".into(), "8.8.8.8".into()] };
        p
    }

    fn ops(steps: &[Step]) -> Vec<Op> {
        steps
            .iter()
            .map(|s| match s {
                Step::Windows(w) => {
                    assert_eq!(w.index, 7, "chaque étape vise la carte par son index");
                    w.op.clone()
                }
                Step::Command(_) => panic!("aucun programme lancé sous Windows"),
            })
            .collect()
    }

    #[test]
    fn static_ipv4_plan() {
        let o = ops(&Native.plan_apply(&adapter(), &static_profile()).unwrap());
        assert_eq!(o[0], Op::ClearStatic(Family::V4));
        assert_eq!(o[1], Op::Dhcp4(false));
        assert_eq!(o[2], Op::Address { family: Family::V4, address: "192.168.1.10".into(), prefix: 24, gateway: Some("192.168.1.1".into()) });
        assert_eq!(o[3], Op::Dns { family: Family::V4, servers: vec!["1.1.1.1".into(), "8.8.8.8".into()] });
    }

    #[test]
    fn static_ipv4_without_gateway_or_dns() {
        let mut p = static_profile();
        p.ipv4.gateway.clear();
        p.ipv4.dns.clear();
        let o = ops(&Native.plan_apply(&adapter(), &p).unwrap());
        assert!(matches!(&o[2], Op::Address { gateway: None, .. }));
        assert_eq!(o[3], Op::Dns { family: Family::V4, servers: vec![] });
    }

    #[test]
    fn static_ipv6_plan() {
        let mut p = Profile::default();
        p.ipv6 = IpConfig { mode: Mode::Static, address: "2001:db8::10".into(), prefix: 64, gateway: "fe80::1".into(), dns: vec!["2606:4700::1111".into()] };
        let o = ops(&Native.plan_apply(&adapter(), &p).unwrap());
        assert!(o.contains(&Op::Address { family: Family::V6, address: "2001:db8::10".into(), prefix: 64, gateway: Some("fe80::1".into()) }));
        assert!(o.contains(&Op::Dns { family: Family::V6, servers: vec!["2606:4700::1111".into()] }));
        assert!(!o.contains(&Op::RouterDiscovery6));
    }

    #[test]
    fn reset_dhcp_covers_v4_v6_and_dns() {
        let o = ops(&Native.plan_reset_dhcp(&adapter()).unwrap());
        assert!(o.contains(&Op::ClearStatic(Family::V4)));
        assert!(o.contains(&Op::ClearStatic(Family::V6)));
        assert!(o.contains(&Op::Dhcp4(true)));
        assert!(o.contains(&Op::RouterDiscovery6));
        assert!(o.contains(&Op::Dns { family: Family::V4, servers: vec![] }));
        assert!(o.contains(&Op::Dns { family: Family::V6, servers: vec![] }));
        assert!(!o.iter().any(|x| matches!(x, Op::Address { .. })));
    }

    #[test]
    fn dhcp_asks_for_a_lease_static_does_not() {
        let o = ops(&Native.plan_reset_dhcp(&adapter()).unwrap());
        let i = o.iter().position(|x| *x == Op::RenewDhcp4 { release: false }).expect("demande de bail");
        assert!(i > o.iter().position(|x| *x == Op::Dhcp4(true)).unwrap(), "après l'activation du DHCP");
        let s = ops(&Native.plan_apply(&adapter(), &static_profile()).unwrap());
        assert!(!s.iter().any(|x| matches!(x, Op::RenewDhcp4 { .. })));
    }

    #[test]
    fn renew_and_flush_plans() {
        assert_eq!(ops(&Native.plan_renew(&adapter()).unwrap()), vec![Op::RenewDhcp4 { release: true }]);
        assert_eq!(ops(&Native.plan_restart(&adapter()).unwrap()), vec![Op::Restart]);
        let f = Native.plan_forwarding(&adapter(), true).unwrap();
        assert_eq!(ops(&f)[0], Op::Forwarding { family: Family::V4, on: true });
        assert!(f[1].optional(), "IPv6 facultatif");
        assert_eq!(f[0].line(), "[Ethernet 2] ipv4 forwarding=on");
        let x = parse_extras("I\tEthernet\t2\t1\t1\nI\tWi-Fi\t2\t1\t0\nI\tVPN\t2\t0\n");
        assert_eq!((x[0].forwarding, x[1].forwarding, x[2].forwarding), (Some(true), Some(false), None));
        let f = Native.plan_flush_dns();
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].line(), "[DNS] dns flush-cache");
    }

    #[test]
    fn confirmation_lines_are_readable() {
        let s = Native.plan_apply(&adapter(), &static_profile()).unwrap();
        let l: Vec<String> = s.iter().map(Step::line).collect();
        assert_eq!(l[2], "[Ethernet 2] ipv4 address=192.168.1.10/24 gateway=192.168.1.1");
        assert_eq!(l[3], "[Ethernet 2] ipv4 dns=1.1.1.1,8.8.8.8");
    }

    #[test]
    fn bad_adapter_name_is_refused() {
        let a = Adapter { id: "x\ny".into(), ..Adapter::default() };
        assert_eq!(Native.plan_reset_dhcp(&a), Err(PlanError::BadName));
    }

    #[test]
    fn parses_read_lines() {
        let text = "I\tEthernet\tIPv4\tEnabled\r\nI\tEthernet\tIPv6\tDisabled\r\n\
                    D\tEthernet\t2\t192.168.1.1,8.8.8.8\r\nD\tEthernet\t23\tfe80::1\r\n\
                    G\tEthernet\t\t192.168.1.1\r\nG\tEthernet\t\t::\r\nG\tWi-Fi\t\tfe80::1\r\n";
        let x = parse_extras(text);
        assert_eq!(x.len(), 2);
        let e = &x[0];
        assert_eq!((e.id.as_str(), e.dhcp4, e.dhcp6), ("Ethernet", Some(true), Some(false)));
        assert_eq!(e.dns.len(), 3);
        assert_eq!(e.gateways, vec!["192.168.1.1".parse::<IpAddr>().unwrap()]);
        assert_eq!(x[1].gateways.len(), 1);
    }

    #[test]
    fn parses_numeric_read_lines() {
        // Valeurs brutes de WMI : familles 2 / 23, DHCP 1 / 0, média connecté 1 / 2.
        let x = parse_extras("I\tEthernet\t2\t1\nI\tEthernet\t23\t0\nA\tEthernet\t2\t802.3\tTrue\n");
        assert_eq!((x[0].dhcp4, x[0].dhcp6, x[0].connected), (Some(true), Some(false), Some(false)));
    }

    #[test]
    fn parses_adapter_state_and_kind_lines() {
        let text = "A\tEthernet\tConnected\t802.3\tTrue\r\nA\tBluetooth Network Connection\tDisconnected\tBluetooth\tTrue\r\nA\tvEthernet\tConnected\tUnspecified\tFalse\r\n";
        let x = parse_extras(text);
        assert_eq!(x.len(), 3);
        assert_eq!((x[0].connected, x[0].hints.media.as_deref(), x[0].hints.hardware), (Some(true), Some("802.3"), Some(true)));
        assert_eq!((x[1].connected, x[1].hints.media.as_deref()), (Some(false), Some("Bluetooth")));
        assert_eq!((x[2].hints.media.as_deref(), x[2].hints.hardware), (None, Some(false)));
    }

    #[test]
    fn bluetooth_uses_the_same_operations() {
        // Le PAN Bluetooth est de l'IP classique : même plan, visé par son index.
        let a = Adapter { id: "Bluetooth Network Connection".into(), index: 7, kind: crate::kind::AdapterKind::Bluetooth, ..Adapter::default() };
        assert!(ops(&Native.plan_reset_dhcp(&a).unwrap()).contains(&Op::Dhcp4(true)));
    }
}
