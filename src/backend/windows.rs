//! Backend Windows : `netsh interface ipv4/ipv6` pour l'application (commande d'origine
//! du système, présente partout) et PowerShell en lecture seule.
//!
//! La lecture passe par PowerShell (`Get-NetIPInterface`, `Get-DnsClientServerAddress`,
//! `Get-NetRoute`) plutôt que par la sortie de `netsh`, traduite selon la langue de
//! Windows et donc impossible à analyser de façon fiable. Les adresses sont émises en
//! lignes simples séparées par des tabulations.

use super::{capture, check_name, CommandSpec, Extra, NetBackend, PlanError};
use crate::model::{Adapter, IpConfig, Mode, Profile};
use crate::validate::prefix_to_mask;
use std::net::IpAddr;

pub struct Netsh;

/// Script de lecture : types de lignes `I` (DHCP), `D` (DNS), `G` (passerelle) et
/// `A` (état du média, type physique, matériel réel).
const READ_SCRIPT: &str = "[Console]::OutputEncoding=[Text.Encoding]::UTF8;\
$ErrorActionPreference='SilentlyContinue';\
Get-NetIPInterface | ForEach-Object { \"I`t$($_.InterfaceAlias)`t$($_.AddressFamily)`t$($_.Dhcp)\" };\
Get-DnsClientServerAddress | ForEach-Object { \"D`t$($_.InterfaceAlias)`t$($_.AddressFamily)`t$($_.ServerAddresses -join ',')\" };\
Get-NetRoute -DestinationPrefix '0.0.0.0/0','::/0' | ForEach-Object { \"G`t$($_.InterfaceAlias)`t`t$($_.NextHop)\" };\nGet-NetAdapter | ForEach-Object { \"A`t$($_.Name)`t$($_.MediaConnectionState)`t$($_.PhysicalMediaType)`t$($_.HardwareInterface)\" }";

/// Famille (4 ou 6) d'après le texte de PowerShell : « IPv4 », « 2 », « IPv6 », « 23 ».
fn family(s: &str) -> Option<u8> {
    match s.trim() {
        "IPv4" | "2" => Some(4),
        "IPv6" | "23" => Some(6),
        _ => None,
    }
}

/// Analyse la sortie de `READ_SCRIPT`.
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
                match family(f[2]) {
                    Some(4) => x.dhcp4 = Some(dhcp),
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

/// Chaîne PowerShell entre apostrophes : seule l'apostrophe est spéciale, on la double.
fn ps_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

fn netsh(args: &[&str]) -> CommandSpec {
    let mut full = vec!["interface"];
    full.extend_from_slice(args);
    CommandSpec::new("netsh", &full)
}

/// DNS d'une famille : remplace la liste (premier serveur) puis ajoute les suivants à leur
/// rang ; liste vide = DNS automatiques.
fn dns_plan(fam: &str, name: &str, dns: &[String]) -> Vec<CommandSpec> {
    let n = format!("name={name}");
    let Some((first, rest)) = dns.split_first() else {
        return vec![netsh(&[fam, "set", "dnsservers", &n, "source=dhcp"])];
    };
    let mut cmds = vec![netsh(&[fam, "set", "dnsservers", &n, "source=static", &format!("address={first}"), "validate=no"])];
    for (i, d) in rest.iter().enumerate() {
        cmds.push(netsh(&[fam, "add", "dnsservers", &n, &format!("address={d}"), &format!("index={}", i + 2), "validate=no"]));
    }
    cmds
}

/// Nettoie ce qu'une configuration IPv6 manuelle a laissé : adresses manuelles et route
/// par défaut persistante (celles apprises automatiquement ne sont pas touchées).
fn v6_cleanup(name: &str) -> CommandSpec {
    let n = ps_quote(name);
    let script = format!(
        "$ErrorActionPreference='SilentlyContinue';\
         Get-NetIPAddress -InterfaceAlias {n} -AddressFamily IPv6 -PrefixOrigin Manual | Remove-NetIPAddress -Confirm:$false;\
         Get-NetRoute -InterfaceAlias {n} -DestinationPrefix '::/0' -PolicyStore PersistentStore | Remove-NetRoute -Confirm:$false"
    );
    CommandSpec::new("powershell", &["-NoProfile", "-NonInteractive", "-Command", &script]).optional()
}

fn plan_v4(name: &str, c: &IpConfig) -> Vec<CommandSpec> {
    let n = format!("name={name}");
    if c.mode == Mode::Dhcp {
        return vec![netsh(&["ipv4", "set", "address", &n, "source=dhcp"]), netsh(&["ipv4", "set", "dnsservers", &n, "source=dhcp"])];
    }
    let mask = prefix_to_mask(c.prefix).to_string();
    let gw = if c.gateway.is_empty() { "gateway=none".to_owned() } else { format!("gateway={}", c.gateway) };
    let mut cmds = vec![netsh(&["ipv4", "set", "address", &n, "source=static", &format!("address={}", c.address), &format!("mask={mask}"), &gw])];
    cmds.extend(dns_plan("ipv4", name, &c.dns));
    cmds
}

fn plan_v6(name: &str, c: &IpConfig) -> Vec<CommandSpec> {
    let i = format!("interface={name}");
    let n = format!("name={name}");
    let mut cmds = vec![v6_cleanup(name)];
    if c.mode == Mode::Dhcp {
        cmds.push(netsh(&["ipv6", "set", "interface", &i, "routerdiscovery=dhcp"]).optional());
        cmds.push(netsh(&["ipv6", "set", "dnsservers", &n, "source=dhcp"]));
        return cmds;
    }
    cmds.push(netsh(&["ipv6", "add", "address", &i, &format!("address={}/{}", c.address, c.prefix), "store=persistent"]));
    if !c.gateway.is_empty() {
        cmds.push(netsh(&["ipv6", "add", "route", "prefix=::/0", &i, &format!("nexthop={}", c.gateway), "store=persistent"]));
    }
    cmds.extend(dns_plan("ipv6", name, &c.dns));
    cmds
}

impl NetBackend for Netsh {
    fn name(&self) -> &'static str {
        "netsh"
    }

    fn read_extras(&self) -> Vec<Extra> {
        capture("powershell", &["-NoProfile", "-NonInteractive", "-Command", READ_SCRIPT]).map(|t| parse_extras(&t)).unwrap_or_default()
    }

    fn plan_apply(&self, adapter: &Adapter, profile: &Profile) -> Result<Vec<CommandSpec>, PlanError> {
        check_name(&adapter.id)?;
        let mut cmds = plan_v4(&adapter.id, &profile.ipv4);
        cmds.extend(plan_v6(&adapter.id, &profile.ipv6));
        Ok(cmds)
    }

    fn plan_reset_dhcp(&self, adapter: &Adapter) -> Result<Vec<CommandSpec>, PlanError> {
        let auto = Profile::default();
        self.plan_apply(adapter, &auto)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adapter() -> Adapter {
        Adapter { id: "Ethernet 2".into(), ..Adapter::default() }
    }

    fn static_profile() -> Profile {
        let mut p = Profile { name: "x".into(), adapter: "Ethernet 2".into(), ..Profile::default() };
        p.ipv4 = IpConfig { mode: Mode::Static, address: "192.168.1.10".into(), prefix: 24, gateway: "192.168.1.1".into(), dns: vec!["1.1.1.1".into(), "8.8.8.8".into()] };
        p
    }

    fn lines(cmds: &[CommandSpec]) -> Vec<String> {
        cmds.iter().map(|c| format!("{} {}", c.program, c.args.join(" "))).collect()
    }

    #[test]
    fn static_ipv4_commands() {
        let l = lines(&Netsh.plan_apply(&adapter(), &static_profile()).unwrap());
        assert_eq!(l[0], "netsh interface ipv4 set address name=Ethernet 2 source=static address=192.168.1.10 mask=255.255.255.0 gateway=192.168.1.1");
        assert_eq!(l[1], "netsh interface ipv4 set dnsservers name=Ethernet 2 source=static address=1.1.1.1 validate=no");
        assert_eq!(l[2], "netsh interface ipv4 add dnsservers name=Ethernet 2 address=8.8.8.8 index=2 validate=no");
    }

    #[test]
    fn static_ipv4_without_gateway_or_dns() {
        let mut p = static_profile();
        p.ipv4.gateway.clear();
        p.ipv4.dns.clear();
        let l = lines(&Netsh.plan_apply(&adapter(), &p).unwrap());
        assert!(l[0].ends_with("gateway=none"));
        assert_eq!(l[1], "netsh interface ipv4 set dnsservers name=Ethernet 2 source=dhcp");
    }

    #[test]
    fn static_ipv6_commands() {
        let mut p = Profile::default();
        p.ipv6 = IpConfig { mode: Mode::Static, address: "2001:db8::10".into(), prefix: 64, gateway: "fe80::1".into(), dns: vec!["2606:4700::1111".into()] };
        let l = lines(&Netsh.plan_apply(&adapter(), &p).unwrap());
        assert!(l.iter().any(|c| c == "netsh interface ipv6 add address interface=Ethernet 2 address=2001:db8::10/64 store=persistent"));
        assert!(l.iter().any(|c| c.contains("add route prefix=::/0") && c.contains("nexthop=fe80::1")));
        assert!(l.iter().any(|c| c.contains("ipv6 set dnsservers") && c.contains("source=static")));
    }

    #[test]
    fn reset_dhcp_covers_v4_v6_and_dns() {
        let l = lines(&Netsh.plan_reset_dhcp(&adapter()).unwrap());
        assert!(l.iter().any(|c| c.contains("ipv4 set address") && c.contains("source=dhcp")));
        assert!(l.iter().any(|c| c.contains("ipv4 set dnsservers") && c.contains("source=dhcp")));
        assert!(l.iter().any(|c| c.contains("ipv6 set dnsservers") && c.contains("source=dhcp")));
        assert!(l.iter().any(|c| c.starts_with("powershell")));
        assert!(!l.iter().any(|c| c.contains("source=static")));
    }

    #[test]
    fn powershell_name_is_quoted() {
        assert_eq!(ps_quote("it's"), "'it''s'");
        let c = v6_cleanup("a'b; calc");
        assert!(c.args.last().unwrap().contains("'a''b; calc'"));
        assert!(c.optional);
    }

    #[test]
    fn bad_adapter_name_is_refused() {
        let a = Adapter { id: "x\ny".into(), ..Adapter::default() };
        assert_eq!(Netsh.plan_reset_dhcp(&a), Err(PlanError::BadName));
    }

    #[test]
    fn parses_powershell_output() {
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
    fn parses_adapter_state_and_kind_lines() {
        let text = "A\tEthernet\tConnected\t802.3\tTrue\r\nA\tBluetooth Network Connection\tDisconnected\tBluetooth\tTrue\r\nA\tvEthernet\tConnected\tUnspecified\tFalse\r\n";
        let x = parse_extras(text);
        assert_eq!(x.len(), 3);
        assert_eq!((x[0].connected, x[0].hints.media.as_deref(), x[0].hints.hardware), (Some(true), Some("802.3"), Some(true)));
        assert_eq!((x[1].connected, x[1].hints.media.as_deref()), (Some(false), Some("Bluetooth")));
        assert_eq!((x[2].hints.media.as_deref(), x[2].hints.hardware), (None, Some(false)));
    }

    #[test]
    fn bluetooth_uses_the_same_netsh_commands() {
        // Le PAN Bluetooth est de l'IP classique : netsh vise la carte par son nom convivial.
        let a = Adapter { id: "Bluetooth Network Connection".into(), kind: crate::kind::AdapterKind::Bluetooth, ..Adapter::default() };
        let l = lines(&Netsh.plan_reset_dhcp(&a).unwrap());
        assert!(l[0].contains("name=Bluetooth Network Connection") || l[1].contains("name=Bluetooth Network Connection"));
    }
}
