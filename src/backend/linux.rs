//! Backend Linux : NetworkManager via `nmcli`.
//!
//! On modifie la *connexion* active de la carte (persistante, survit au redémarrage),
//! puis on la réactive. Les noms de champs de `nmcli -t` ne sont pas traduits, ce qui
//! rend la lecture fiable quelle que soit la langue du système.

use super::{capture, check_name, CommandSpec, Details, Extra, NetBackend, PlanError, Step};
use crate::kind::{parse_devtype, parse_nm_types};
use crate::model::{Adapter, IpConfig, Mode, Profile};
use std::net::IpAddr;

pub struct NmCli;

/// Sépare une ligne du mode terse de nmcli (`CLE:valeur`, les `:` de la valeur sont
/// échappés en `\:` et les `\` en `\\`).
fn split_terse(line: &str) -> Option<(String, String)> {
    let mut key = String::new();
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c == ':' {
            let mut value = String::new();
            while let Some(c) = chars.next() {
                if c == '\\' {
                    if let Some(n) = chars.next() {
                        value.push(n);
                    }
                } else {
                    value.push(c);
                }
            }
            return Some((key, value));
        }
        key.push(c);
    }
    None
}

/// Analyse la sortie de `nmcli -t -f GENERAL.DEVICE,... device show` (un bloc par carte,
/// chaque bloc commençant par `GENERAL.DEVICE`). Les méthodes DHCP sont lues à part.
pub fn parse_device_show(text: &str) -> Vec<Extra> {
    let mut out: Vec<Extra> = vec![];
    for line in text.lines() {
        let Some((key, value)) = split_terse(line) else { continue };
        // `IP4.DNS[1]` -> `IP4.DNS`
        let key = key.split('[').next().unwrap_or("").to_owned();
        if key == "GENERAL.DEVICE" {
            out.push(Extra { id: value, ..Extra::default() });
            continue;
        }
        let Some(x) = out.last_mut() else { continue };
        match key.as_str() {
            "GENERAL.CONNECTION" if !value.is_empty() && value != "--" => x.connection = Some(value),
            "IP4.DNS" | "IP6.DNS" => x.dns.extend(value.parse::<IpAddr>().ok()),
            "IP4.GATEWAY" | "IP6.GATEWAY" => x.gateways.extend(value.parse::<IpAddr>().ok()),
            _ => {}
        }
    }
    out
}

/// État du lien d'après `operstate` (et `carrier` quand `operstate` ne sait pas : « unknown »
/// est fréquent sur tun, bnep, bridges).
pub fn parse_link_state(operstate: &str, carrier: Option<&str>) -> Option<bool> {
    match operstate.trim() {
        "up" => Some(true),
        "down" | "lowerlayerdown" | "notpresent" => Some(false),
        _ => match carrier.map(str::trim) {
            Some("1") => Some(true),
            Some("0") => Some(false),
            _ => None,
        },
    }
}

/// Complète (ou crée) l'`Extra` de chaque interface avec ce que dit `/sys/class/net` :
/// type ARPHRD, `DEVTYPE`, présence d'un matériel, état du lien ; et le type NetworkManager.
fn read_sysfs_hints(extras: &mut Vec<Extra>) {
    let nm_types = capture("nmcli", &["-t", "-f", "DEVICE,TYPE", "device"]).map(|t| parse_nm_types(&t)).unwrap_or_default();
    let Ok(dir) = std::fs::read_dir("/sys/class/net") else { return };
    for entry in dir.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = entry.path();
        let read = |f: &str| std::fs::read_to_string(path.join(f)).ok();
        let idx = match extras.iter().position(|x| x.id == name) {
            Some(i) => i,
            None => {
                extras.push(Extra { id: name.clone(), ..Extra::default() });
                extras.len() - 1
            }
        };
        let x = &mut extras[idx];
        x.hints.sys_type = read("type").and_then(|t| t.trim().parse().ok());
        x.hints.devtype = read("uevent").and_then(|u| parse_devtype(&u));
        x.hints.hardware = Some(path.join("device").exists());
        x.hints.nm_type = nm_types.iter().find(|(d, _)| d == &name).map(|(_, t)| t.clone());
        // Routage IPv4 de l'interface (page « Routes »).
        x.forwarding = std::fs::read_to_string(format!("/proc/sys/net/ipv4/conf/{name}/forwarding")).ok().map(|v| v.trim() == "1");
        if let Some(state) = read("operstate") {
            x.connected = parse_link_state(&state, read("carrier").as_deref());
        }
    }
}

/// `Some(true)` = automatique, `Some(false)` = manuel, `None` = autre (désactivé, lien local…).
fn method_is_auto(method: &str) -> Option<bool> {
    match method.trim() {
        "auto" | "dhcp" => Some(true),
        "manual" => Some(false),
        _ => None,
    }
}

/// Famille de paramètres NetworkManager (`ipv4.*` / `ipv6.*`) pour un profil.
fn modify_args(con: &str, fam: &str, c: &IpConfig) -> Vec<String> {
    let mut a: Vec<String> = ["connection", "modify", "id", con].iter().map(|s| (*s).to_owned()).collect();
    let mut set = |k: &str, v: String| {
        a.push(format!("{fam}.{k}"));
        a.push(v);
    };
    if c.mode == Mode::Dhcp {
        // Valeurs vides : efface la configuration manuelle (adresse, passerelle, DNS).
        set("method", "auto".into());
        set("addresses", String::new());
        set("gateway", String::new());
        set("dns", String::new());
    } else {
        set("method", "manual".into());
        set("addresses", format!("{}/{}", c.address, c.prefix));
        set("gateway", c.gateway.clone());
        set("dns", c.dns.join(","));
    }
    a
}

impl NetBackend for NmCli {
    fn name(&self) -> &'static str {
        "nmcli"
    }

    fn read_extras(&self) -> Vec<Extra> {
        let fields = "GENERAL.DEVICE,GENERAL.CONNECTION,IP4.GATEWAY,IP4.DNS,IP6.GATEWAY,IP6.DNS";
        let mut extras = capture("nmcli", &["-t", "-f", fields, "device", "show"]).map(|t| parse_device_show(&t)).unwrap_or_default();
        for x in &mut extras {
            let Some(con) = x.connection.clone() else { continue };
            if let Some(text) = capture("nmcli", &["-g", "ipv4.method,ipv6.method", "connection", "show", "id", &con]) {
                let mut l = text.lines();
                x.dhcp4 = l.next().and_then(method_is_auto);
                x.dhcp6 = l.next().and_then(method_is_auto);
            }
        }
        read_sysfs_hints(&mut extras);
        extras
    }

    fn plan_apply(&self, adapter: &Adapter, profile: &Profile) -> Result<Vec<Step>, PlanError> {
        check_name(&adapter.id)?;
        let con = adapter.connection.as_deref().ok_or(PlanError::NoConnection)?;
        check_name(con)?;
        let mut cmds = vec![
            CommandSpec::from_args("nmcli", modify_args(con, "ipv4", &profile.ipv4)),
            CommandSpec::from_args("nmcli", modify_args(con, "ipv6", &profile.ipv6)),
        ];
        // Réactivation : sans elle, la modification attend la prochaine connexion. Pas pour
        // une connexion Bluetooth (PAN) : `connection up` relancerait l'appairage avec
        // l'appareil distant ; les réglages IP sont les mêmes (ipv4.* / ipv6.*) et
        // s'appliquent à la prochaine connexion du téléphone.
        if !adapter.kind.is_bluetooth() {
            cmds.push(CommandSpec::new("nmcli", &["connection", "up", "id", con]));
        }
        Ok(cmds.into_iter().map(Step::Command).collect())
    }

    fn plan_reset_dhcp(&self, adapter: &Adapter) -> Result<Vec<Step>, PlanError> {
        self.plan_apply(adapter, &Profile::default())
    }

    /// Nouvelle demande de bail : la connexion est réactivée (NetworkManager relance le
    /// client DHCP).
    fn plan_renew(&self, adapter: &Adapter) -> Result<Vec<Step>, PlanError> {
        check_name(&adapter.id)?;
        let con = adapter.connection.as_deref().ok_or(PlanError::NoConnection)?;
        check_name(con)?;
        Ok(vec![Step::Command(CommandSpec::new("nmcli", &["connection", "up", "id", con]))])
    }

    /// Carte déconnectée puis reconnectée par NetworkManager.
    fn plan_restart(&self, adapter: &Adapter) -> Result<Vec<Step>, PlanError> {
        check_name(&adapter.id)?;
        let mut off = CommandSpec::new("nmcli", &["device", "disconnect", &adapter.id]);
        // Déjà déconnectée : la reconnexion suffit.
        off.optional = true;
        Ok(vec![Step::Command(off), Step::Command(CommandSpec::new("nmcli", &["device", "connect", &adapter.id]))])
    }

    /// Routage par `sysctl` (non conservé au redémarrage : NetworkManager ne le gère pas).
    /// Un point dans le nom (VLAN « eth0.10 ») s'écrit « / » dans une clé sysctl.
    fn plan_forwarding(&self, adapter: &Adapter, on: bool) -> Result<Vec<Step>, PlanError> {
        check_name(&adapter.id)?;
        let iface = adapter.id.replace('.', "/");
        let v = if on { "1" } else { "0" };
        let v4 = CommandSpec::from_args("sysctl", vec!["-w".into(), format!("net.ipv4.conf.{iface}.forwarding={v}")]);
        let mut v6 = CommandSpec::from_args("sysctl", vec!["-w".into(), format!("net.ipv6.conf.{iface}.forwarding={v}")]);
        v6.optional = true;
        Ok(vec![Step::Command(v4), Step::Command(v6)])
    }

    /// Nom de la connexion NetworkManager (le nom de l'interface du noyau ne change pas).
    fn plan_rename(&self, adapter: &Adapter, name: &str) -> Result<Vec<Step>, PlanError> {
        check_name(name)?;
        let con = adapter.connection.as_deref().ok_or(PlanError::NoConnection)?;
        check_name(con)?;
        Ok(vec![Step::Command(CommandSpec::new("nmcli", &["connection", "modify", "id", con, "connection.id", name]))])
    }

    fn rename_changes_id(&self) -> bool {
        false
    }

    /// Cache DNS de systemd-resolved (résolveur par défaut des distributions courantes).
    fn plan_flush_dns(&self) -> Vec<Step> {
        vec![Step::Command(CommandSpec::new("resolvectl", &["flush-caches"]))]
    }

    fn read_state(&self, adapter: &Adapter) -> Option<super::state::IfaceState> {
        check_name(&adapter.id).ok()?;
        let fields = "IP4.ADDRESS,IP4.GATEWAY,IP4.DNS,IP6.ADDRESS,IP6.GATEWAY,IP6.DNS";
        let text = capture("nmcli", &["-t", "-f", fields, "device", "show", &adapter.id])?;
        let mut s = parse_state(&text);
        let con = adapter.connection.as_deref()?;
        s.dhcp4 = capture("nmcli", &["-g", "ipv4.method", "connection", "show", "id", con]).and_then(|m| method_is_auto(&m));
        Some(s)
    }

    fn details(&self, adapter: &Adapter) -> Details {
        let mut d = Details::default();
        if check_name(&adapter.id).is_err() {
            return d;
        }
        let sys = std::path::Path::new("/sys/class/net").join(&adapter.id);
        let read = |f: &str| std::fs::read_to_string(sys.join(f)).ok().and_then(|v| v.trim().parse::<i64>().ok());
        // Vitesse en Mbit/s dans sysfs (-1 ou absente : inconnue, carte sans fil).
        d.speed = read("speed").filter(|v| *v > 0).map(|v| v as u64 * 1_000_000);
        d.mtu = read("mtu").map(|v| v as u32);
        if let Some(text) = capture("nmcli", &["-t", "-f", "DHCP4.OPTION,IP4.DOMAIN", "device", "show", &adapter.id]) {
            parse_dhcp_details(&text, &mut d);
        }
        d
    }
}

/// Adresses, passerelles et DNS de `nmcli -t -f IP4.ADDRESS,… device show <carte>`.
pub fn parse_state(text: &str) -> super::state::IfaceState {
    let mut s = super::state::IfaceState::default();
    for line in text.lines() {
        let Some((key, value)) = split_terse(line) else { continue };
        let key = key.split('[').next().unwrap_or("").to_owned();
        match key.as_str() {
            "IP4.ADDRESS" | "IP6.ADDRESS" => {
                if let Some((ip, p)) = value.split_once('/') {
                    if let (Ok(ip), Ok(p)) = (ip.parse(), p.parse()) {
                        s.addresses.push((ip, p));
                    }
                }
            }
            "IP4.GATEWAY" | "IP6.GATEWAY" => s.gateways.extend(value.parse::<IpAddr>().ok()),
            "IP4.DNS" | "IP6.DNS" => s.dns.extend(value.parse::<IpAddr>().ok()),
            _ => {}
        }
    }
    s
}

/// Serveur DHCP, bail et domaine, d'après les options DHCP vues par NetworkManager
/// (`dhcp_server_identifier`, `expiry` en secondes Unix, `dhcp_lease_time`).
pub fn parse_dhcp_details(text: &str, d: &mut Details) {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|t| t.as_secs() as i64).unwrap_or(0);
    let (mut expiry, mut lease) = (None, None);
    for line in text.lines() {
        let Some((key, value)) = split_terse(line) else { continue };
        if key.starts_with("IP4.DOMAIN") && !value.is_empty() {
            d.dns_suffix = Some(value);
            continue;
        }
        let Some((k, v)) = value.split_once(" = ") else { continue };
        match k.trim() {
            "dhcp_server_identifier" => d.dhcp_server = Some(v.trim().to_owned()),
            "expiry" => expiry = v.trim().parse::<i64>().ok(),
            "dhcp_lease_time" => lease = v.trim().parse::<i64>().ok(),
            _ => {}
        }
    }
    if let Some(e) = expiry {
        d.lease_left = Some(e - now);
        if let Some(l) = lease {
            d.lease_age = Some((now - (e - l)).max(0) as u64);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adapter() -> Adapter {
        Adapter { id: "eth0".into(), connection: Some("Wired connection 1".into()), ..Adapter::default() }
    }

    #[test]
    fn static_v4_modify_arguments() {
        let mut p = Profile::default();
        p.ipv4 = IpConfig { mode: Mode::Static, address: "192.168.1.10".into(), prefix: 24, gateway: "192.168.1.1".into(), dns: vec!["1.1.1.1".into(), "8.8.8.8".into()] };
        let c = NmCli.plan_apply(&adapter(), &p).unwrap();
        assert_eq!(
            c[0].command().unwrap().args,
            ["connection", "modify", "id", "Wired connection 1", "ipv4.method", "manual", "ipv4.addresses", "192.168.1.10/24", "ipv4.gateway", "192.168.1.1", "ipv4.dns", "1.1.1.1,8.8.8.8"]
        );
        // IPv6 resté automatique et réactivation en dernier.
        assert!(c[1].command().unwrap().args.contains(&"auto".to_owned()));
        assert_eq!(c[2].command().unwrap().args, ["connection", "up", "id", "Wired connection 1"]);
    }

    #[test]
    fn reset_dhcp_clears_manual_settings() {
        let c = NmCli.plan_reset_dhcp(&adapter()).unwrap();
        for (i, fam) in ["ipv4", "ipv6"].iter().enumerate() {
            let a = &c[i].command().unwrap().args;
            let pos = a.iter().position(|x| x == &format!("{fam}.dns")).unwrap();
            assert_eq!(a[pos + 1], "");
            assert!(a.contains(&"auto".to_owned()));
            assert!(!a.contains(&"manual".to_owned()));
        }
    }

    #[test]
    fn bluetooth_connection_is_modified_but_not_reactivated() {
        let a = Adapter { kind: crate::kind::AdapterKind::Bluetooth, ..adapter() };
        let c = NmCli.plan_apply(&a, &Profile::default()).unwrap();
        assert_eq!(c.len(), 2);
        assert!(c.iter().filter_map(Step::command).all(|x| x.args.first().map(String::as_str) == Some("connection") && x.args.get(1).map(String::as_str) == Some("modify")));
    }

    #[test]
    fn link_state_from_operstate_and_carrier() {
        assert_eq!(parse_link_state("up
", None), Some(true));
        assert_eq!(parse_link_state("down", Some("1")), Some(false));
        assert_eq!(parse_link_state("unknown", Some("1
")), Some(true));
        assert_eq!(parse_link_state("unknown", Some("0")), Some(false));
        assert_eq!(parse_link_state("unknown", None), None);
    }

    #[test]
    fn needs_a_connection() {
        let a = Adapter { id: "eth0".into(), ..Adapter::default() };
        assert_eq!(NmCli.plan_reset_dhcp(&a), Err(PlanError::NoConnection));
    }

    #[test]
    fn parses_device_show() {
        let text = "GENERAL.DEVICE:eth0\nGENERAL.CONNECTION:Wired connection 1\nIP4.GATEWAY:192.168.1.1\n\
                    IP4.DNS[1]:192.168.1.1\nIP4.DNS[2]:1.1.1.1\nIP6.GATEWAY:fe80\\:\\:1\nIP6.DNS[1]:2606\\:4700\\:\\:1111\n\
                    \nGENERAL.DEVICE:lo\nGENERAL.CONNECTION:--\nIP4.GATEWAY:--\n";
        let x = parse_device_show(text);
        assert_eq!(x.len(), 2);
        assert_eq!(x[0].connection.as_deref(), Some("Wired connection 1"));
        assert_eq!(x[0].dns.len(), 3);
        assert_eq!(x[0].gateways.len(), 2);
        assert_eq!(x[1].connection, None);
        assert!(x[1].gateways.is_empty());
    }

    #[test]
    fn dhcp_method_detection() {
        assert_eq!(method_is_auto("auto"), Some(true));
        assert_eq!(method_is_auto("manual"), Some(false));
        assert_eq!(method_is_auto("link-local"), None);
    }

    #[test]
    fn renew_and_flush_commands() {
        let r = NmCli.plan_renew(&adapter()).unwrap();
        assert_eq!(r[0].command().unwrap().args, ["connection", "up", "id", "Wired connection 1"]);
        assert_eq!(NmCli.plan_flush_dns()[0].command().unwrap().program, "resolvectl");
        let f = NmCli.plan_forwarding(&Adapter { id: "eth0.10".into(), ..Adapter::default() }, true).unwrap();
        assert_eq!(f[0].command().unwrap().args, ["-w", "net.ipv4.conf.eth0/10.forwarding=1"]);
        let r = NmCli.plan_restart(&adapter()).unwrap();
        assert_eq!(r[1].command().unwrap().args, ["device", "connect", "eth0"]);
        let no_con = Adapter { id: "eth1".into(), ..Adapter::default() };
        assert_eq!(NmCli.plan_renew(&no_con), Err(PlanError::NoConnection));
    }

    #[test]
    fn parses_state_and_dhcp_details() {
        let s = parse_state("IP4.ADDRESS[1]:192.168.67.20/24\nIP4.GATEWAY:192.168.67.1\nIP4.DNS[1]:1.1.1.1\nIP6.ADDRESS[1]:fe80::1/64\nIP6.GATEWAY:\n");
        assert_eq!(s.addresses.len(), 2);
        assert_eq!(s.gateways, vec!["192.168.67.1".parse::<IpAddr>().unwrap()]);
        assert_eq!(s.dns.len(), 1);
        let mut d = Details::default();
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
        let text = format!("DHCP4.OPTION[1]:dhcp_server_identifier = 192.168.67.1\nDHCP4.OPTION[2]:expiry = {}\nDHCP4.OPTION[3]:dhcp_lease_time = 86400\nIP4.DOMAIN[1]:lan\n", now + 3600);
        parse_dhcp_details(&text, &mut d);
        assert_eq!(d.dhcp_server.as_deref(), Some("192.168.67.1"));
        assert_eq!(d.dns_suffix.as_deref(), Some("lan"));
        assert!((d.lease_left.unwrap() - 3600).abs() < 5);
        assert!((d.lease_age.unwrap() as i64 - 82800).abs() < 5);
    }
}
