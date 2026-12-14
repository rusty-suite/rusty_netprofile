//! Windows : lecture et application par le fournisseur WMI NetTCPIP (`root\StandardCimv2`)
//! et l'API IP Helper.
//!
//! Ce sont les classes qu'utilisent les commandes réseau de Windows (`Get-NetIPInterface`,
//! `New-NetIPAddress`, `Set-NetIPInterface`…), appelées directement : aucun programme
//! n'est lancé. Lancer `netsh` ou PowerShell depuis une application fait réagir les
//! antivirus, et la sortie de `netsh` change avec la langue de Windows.
//!
//! Une configuration existe dans deux magasins : l'actif (en cours) et le persistant
//! (relu au démarrage). Les suppressions visent les deux ; les créations et changements
//! sans magasin précisé s'appliquent aux deux, comme les commandes de Windows.

use super::windows::{Family, Op};
use serde::Deserialize;
use std::collections::HashMap;
use windows::core::BSTR;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::System::Wmi::{IWbemContext, WbemContext, WBEM_FLAG_RETURN_WBEM_COMPLETE, WBEM_GENERIC_FLAG_TYPE};
use wmi::{COMLibrary, Variant, WMIConnection};

const NAMESPACE: &str = "root\\StandardCimv2";
/// `PutInstance` : modifier une instance existante, jamais en créer une.
const WBEM_FLAG_UPDATE_ONLY: WBEM_GENERIC_FLAG_TYPE = WBEM_GENERIC_FLAG_TYPE(1);
/// `MSFT_NetIPAddress.PrefixOrigin` : adresse saisie à la main.
const PREFIX_ORIGIN_MANUAL: u32 = 1;

/// COM du fil courant (déjà initialisé par l'interface : on le réutilise).
fn com() -> Result<COMLibrary, String> {
    // SAFETY : repli seulement quand COM est déjà initialisé sur ce fil.
    Ok(COMLibrary::new().unwrap_or_else(|_| unsafe { COMLibrary::assume_initialized() }))
}

/// Connexion au fournisseur NetTCPIP, sur le magasin actif ou persistant.
fn connect(persistent: bool) -> Result<WMIConnection, String> {
    let mut con = WMIConnection::with_namespace_path(NAMESPACE, com()?).map_err(|e| format!("WMI : {e}"))?;
    if persistent {
        con.ctx().set_value("PolicyStore", "PersistentStore").map_err(|e| e.to_string())?;
    }
    Ok(con)
}

/// Contexte d'un appel direct (suppression, modification) sur le magasin persistant.
fn store_context(persistent: bool) -> Result<Option<IWbemContext>, String> {
    if !persistent {
        return Ok(None);
    }
    // SAFETY : objet COM créé et utilisé sur ce fil ; VARIANT libéré à la sortie.
    unsafe {
        let ctx: IWbemContext = CoCreateInstance(&WbemContext, None, CLSCTX_INPROC_SERVER).map_err(|e| e.to_string())?;
        ctx.SetValue(windows::core::w!("PolicyStore"), 0, &VARIANT::from(BSTR::from("PersistentStore"))).map_err(|e| e.to_string())?;
        Ok(Some(ctx))
    }
}

fn af(f: Family) -> u32 {
    match f {
        Family::V4 => 2,
        Family::V6 => 23,
    }
}

/// Chemin WMI d'une instance (seul champ utile pour la supprimer ou la modifier).
#[derive(Deserialize)]
#[allow(non_snake_case)]
struct Path {
    __Path: String,
}

#[derive(Deserialize)]
#[allow(non_snake_case)]
struct RouteRow {
    __Path: String,
    NextHop: Option<String>,
}

fn paths(con: &WMIConnection, wql: &str) -> Vec<String> {
    con.raw_query::<Path>(wql).map(|v| v.into_iter().map(|p| p.__Path).collect()).unwrap_or_default()
}

fn delete(con: &WMIConnection, path: &str, persistent: bool) -> Result<(), String> {
    let ctx = store_context(persistent)?;
    // SAFETY : appel synchrone sur une connexion valide.
    unsafe { con.svc.DeleteInstance(&BSTR::from(path), WBEM_FLAG_RETURN_WBEM_COMPLETE, ctx.as_ref(), None) }.map_err(|e| e.message())
}

/// Modifie une propriété d'une instance existante.
fn put(con: &WMIConnection, path: &str, name: &str, value: VARIANT, persistent: bool) -> Result<(), String> {
    let ctx = store_context(persistent)?;
    // SAFETY : appels synchrones sur une connexion valide ; l'objet lu est modifié puis
    // renvoyé tel quel.
    unsafe {
        let mut obj = None;
        con.svc.GetObject(&BSTR::from(path), WBEM_FLAG_RETURN_WBEM_COMPLETE, ctx.as_ref(), Some(&mut obj), None).map_err(|e| e.message())?;
        let obj = obj.ok_or("WMI : instance introuvable")?;
        obj.Put(&windows::core::HSTRING::from(name), 0, &value, 0).map_err(|e| e.message())?;
        con.svc.PutInstance(&obj, WBEM_FLAG_UPDATE_ONLY, ctx.as_ref(), None).map_err(|e| e.message())
    }
}

/// Exécute une opération du plan sur la carte d'index `index`.
pub fn run(index: u32, op: &Op) -> Result<(), String> {
    match op {
        Op::ClearStatic(f) => clear_static(index, *f),
        Op::Dhcp4(on) => set_interface(index, Family::V4, "Dhcp", VARIANT::from(u8::from(*on))),
        // RouterDiscovery : 1 = activée (adresses et passerelle annoncées par le routeur).
        Op::RouterDiscovery6 => set_interface(index, Family::V6, "RouterDiscovery", VARIANT::from(1i32)),
        Op::Address { family, address, prefix, gateway } => add_address(index, *family, address, *prefix, gateway.as_deref()),
        Op::Dns { family, servers } => set_dns(index, *family, servers),
    }
}

/// Supprime les adresses manuelles et les routes par défaut fixes de la famille, dans les
/// deux magasins. Les adresses et routes apprises (DHCP, annonces) ne sont pas touchées.
fn clear_static(index: u32, f: Family) -> Result<(), String> {
    let prefix = if f == Family::V4 { "0.0.0.0/0" } else { "::/0" };
    let mut fixed_hops = Vec::new();
    for persistent in [true, false] {
        let con = connect(persistent)?;
        let wql = format!("SELECT * FROM MSFT_NetIPAddress WHERE InterfaceIndex={index} AND AddressFamily={} AND PrefixOrigin={PREFIX_ORIGIN_MANUAL}", af(f));
        for p in paths(&con, &wql) {
            delete(&con, &p, persistent)?;
        }
        // Une route fixe est enregistrée dans le magasin persistant ; sa copie active a la
        // même passerelle. Les routes DHCP n'existent que dans le magasin actif.
        let wql = format!("SELECT * FROM MSFT_NetRoute WHERE InterfaceIndex={index} AND DestinationPrefix='{prefix}'");
        for r in con.raw_query::<RouteRow>(&wql).unwrap_or_default() {
            let hop = r.NextHop.unwrap_or_default();
            if persistent {
                fixed_hops.push(hop);
                delete(&con, &r.__Path, true)?;
            } else if fixed_hops.contains(&hop) {
                delete(&con, &r.__Path, false)?;
            }
        }
    }
    Ok(())
}

/// Change une propriété de l'interface IP de la famille (actif, puis persistant s'il existe).
fn set_interface(index: u32, f: Family, name: &str, value: VARIANT) -> Result<(), String> {
    let wql = format!("SELECT * FROM MSFT_NetIPInterface WHERE InterfaceIndex={index} AND AddressFamily={}", af(f));
    let mut done = false;
    for persistent in [false, true] {
        let con = connect(persistent)?;
        for p in paths(&con, &wql) {
            put(&con, &p, name, value.clone(), persistent)?;
            done = true;
        }
    }
    if done {
        Ok(())
    } else {
        Err(format!("interface {index} introuvable"))
    }
}

/// Adresse fixe (et passerelle) : `MSFT_NetIPAddress.Create`, comme `New-NetIPAddress`.
fn add_address(index: u32, f: Family, address: &str, prefix: u8, gateway: Option<&str>) -> Result<(), String> {
    let con = connect(false)?;
    // Types attendus par WMI : uint32 et uint16 en entier signé 32 bits, uint8 tel quel.
    let mut p: HashMap<String, Variant> = HashMap::new();
    p.insert("InterfaceIndex".into(), Variant::I4(index as i32));
    p.insert("AddressFamily".into(), Variant::I4(af(f) as i32));
    p.insert("IPAddress".into(), Variant::String(address.to_owned()));
    p.insert("PrefixLength".into(), Variant::UI1(prefix));
    if let Some(gw) = gateway {
        p.insert("DefaultGateway".into(), Variant::String(gw.to_owned()));
    }
    let out = con.exec_method_native_wrapper("MSFT_NetIPAddress", "MSFT_NetIPAddress", "Create", p).map_err(|e| format!("WMI : {e}"))?;
    let code = out.and_then(|o| o.get_property("ReturnValue").ok());
    match code {
        Some(Variant::UI4(0)) | Some(Variant::I4(0)) | None => Ok(()),
        Some(v) => Err(format!("MSFT_NetIPAddress.Create : {v:?}")),
    }
}

/// Serveurs DNS fixes de la carte ; liste vide = serveurs reçus automatiquement.
/// `SetInterfaceDnsSettings` (Windows 10 2004 et suivants) écrit la configuration
/// persistante et l'applique aussitôt.
fn set_dns(index: u32, f: Family, servers: &[String]) -> Result<(), String> {
    use windows_sys::Win32::NetworkManagement::IpHelper::{ConvertInterfaceIndexToLuid, ConvertInterfaceLuidToGuid, SetInterfaceDnsSettings, DNS_INTERFACE_SETTINGS, DNS_INTERFACE_SETTINGS_VERSION1, DNS_SETTING_IPV6, DNS_SETTING_NAMESERVER};
    use windows_sys::Win32::NetworkManagement::Ndis::NET_LUID_LH;
    let mut list: Vec<u16> = servers.join(",").encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY : structures locales, chaîne terminée par un zéro et vivante pendant l'appel.
    unsafe {
        let mut luid: NET_LUID_LH = std::mem::zeroed();
        if ConvertInterfaceIndexToLuid(index, &mut luid) != 0 {
            return Err(format!("interface {index} introuvable"));
        }
        let mut guid: windows_sys::core::GUID = std::mem::zeroed();
        if ConvertInterfaceLuidToGuid(&luid, &mut guid) != 0 {
            return Err(format!("interface {index} introuvable"));
        }
        let mut settings: DNS_INTERFACE_SETTINGS = std::mem::zeroed();
        settings.Version = DNS_INTERFACE_SETTINGS_VERSION1;
        settings.Flags = u64::from(DNS_SETTING_NAMESERVER) | if f == Family::V6 { u64::from(DNS_SETTING_IPV6) } else { 0 };
        settings.NameServer = list.as_mut_ptr();
        match SetInterfaceDnsSettings(guid, &settings) {
            0 => Ok(()),
            e => Err(std::io::Error::from_raw_os_error(e as i32).to_string()),
        }
    }
}

// ---------------------------------------------------------------------------------------
// Lecture : mêmes informations que l'ancien script, écrites dans le format de lignes lu
// par `windows::parse_extras` (pur et testé).
// ---------------------------------------------------------------------------------------

#[derive(Deserialize)]
#[allow(non_snake_case)]
struct IpInterface {
    InterfaceAlias: String,
    AddressFamily: u32,
    Dhcp: Option<u32>,
}

#[derive(Deserialize)]
#[allow(non_snake_case)]
struct DnsServers {
    InterfaceAlias: String,
    AddressFamily: u32,
    ServerAddresses: Option<Vec<String>>,
}

#[derive(Deserialize)]
#[allow(non_snake_case)]
struct DefaultRoute {
    InterfaceAlias: String,
    NextHop: Option<String>,
}

#[derive(Deserialize)]
#[allow(non_snake_case)]
struct NetAdapter {
    Name: String,
    MediaConnectState: Option<u32>,
    NdisPhysicalMedium: Option<u32>,
    HardwareInterface: Option<bool>,
}

/// Nom du support physique, tel que Windows l'affiche (`PhysicalMediaType`).
pub fn media_name(ndis: u32) -> &'static str {
    match ndis {
        1 => "Wireless LAN",
        2 => "Cable Modem",
        3 => "Phone Line",
        4 => "Power Line",
        5 => "DSL",
        6 => "Fibre Channel",
        7 => "1394",
        8 => "Wireless WAN",
        9 => "Native 802.11",
        10 => "BlueTooth",
        11 => "Infiniband",
        12 => "WiMax",
        13 => "UWB",
        14 => "802.3",
        15 => "802.5",
        16 => "Irda",
        17 => "Wired WAN",
        18 => "Wired Connection Oriented WAN",
        19 => "Other",
        _ => "Unspecified",
    }
}

/// Lignes `I` / `D` / `G` / `A` (voir `windows::parse_extras`).
pub fn read_lines() -> String {
    let Ok(con) = connect(false) else { return String::new() };
    let mut out = String::new();
    for i in con.raw_query::<IpInterface>("SELECT InterfaceAlias, AddressFamily, Dhcp FROM MSFT_NetIPInterface").unwrap_or_default() {
        out += &format!("I\t{}\t{}\t{}\n", i.InterfaceAlias, i.AddressFamily, i.Dhcp.unwrap_or(0));
    }
    for d in con.raw_query::<DnsServers>("SELECT InterfaceAlias, AddressFamily, ServerAddresses FROM MSFT_DNSClientServerAddress").unwrap_or_default() {
        out += &format!("D\t{}\t{}\t{}\n", d.InterfaceAlias, d.AddressFamily, d.ServerAddresses.unwrap_or_default().join(","));
    }
    let wql = "SELECT InterfaceAlias, NextHop FROM MSFT_NetRoute WHERE DestinationPrefix='0.0.0.0/0' OR DestinationPrefix='::/0'";
    for r in con.raw_query::<DefaultRoute>(wql).unwrap_or_default() {
        out += &format!("G\t{}\t\t{}\n", r.InterfaceAlias, r.NextHop.unwrap_or_default());
    }
    for a in con.raw_query::<NetAdapter>("SELECT Name, MediaConnectState, NdisPhysicalMedium, HardwareInterface FROM MSFT_NetAdapter").unwrap_or_default() {
        let hw = a.HardwareInterface.map(|h| if h { "True" } else { "False" }).unwrap_or("");
        out += &format!("A\t{}\t{}\t{}\t{hw}\n", a.Name, a.MediaConnectState.unwrap_or(0), media_name(a.NdisPhysicalMedium.unwrap_or(0)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Machine réelle : lecture sans droits, au moins une carte avec ses familles IP.
    /// Aucun nom ni adresse affiché.
    #[test]
    fn real_read_finds_interfaces() {
        let text = read_lines();
        let x = super::super::windows::parse_extras(&text);
        assert!(!x.is_empty(), "aucune carte lue");
        assert!(x.iter().any(|e| e.dhcp4.is_some()));
        assert!(x.iter().any(|e| e.connected.is_some()));
    }
}

#[cfg(test)]
mod real_apply {
    use super::super::windows::Native;
    use super::super::{execute, NetBackend};
    use crate::model::{IpConfig, Mode, Profile};

    /// Liste des cartes et de leur état (sortie locale uniquement).
    #[test]
    #[ignore]
    fn list_adapters() {
        for a in crate::adapters::read_all(&Native) {
            eprintln!("{:>3} {:<40} connected={:?} up={} dhcp4={:?} kind={:?}", a.index, a.id, a.connected, a.up, a.dhcp4, a.kind);
        }
    }

    /// Applique une configuration fixe puis remet le DHCP sur la carte désignée par
    /// `RUSTY_NETPROFILE_TEST_INDEX` (une carte déconnectée), en administrateur.
    /// Résultat dans `%TEMP%\rusty_netprofile_apply.txt`.
    #[test]
    #[ignore]
    fn real_static_then_dhcp() {
        let out = std::env::temp_dir().join("rusty_netprofile_apply.txt");
        // L'environnement ne suit pas la relance UAC : l'index passe par un fichier.
        let index_file = std::env::temp_dir().join("rusty_netprofile_index.txt");
        if let Ok(v) = std::env::var("RUSTY_NETPROFILE_TEST_INDEX") {
            std::fs::write(&index_file, v).unwrap();
        }
        let Ok(index) = std::fs::read_to_string(&index_file).map(|v| v.trim().parse::<u32>().unwrap()) else { return };
        if !rusty_core::elevate::is_elevated() {
            let _ = std::fs::remove_file(&out);
            let args = ["backend::win_native::real_apply::real_static_then_dhcp", "--ignored", "--exact", "--nocapture"].map(String::from);
            let _ = rusty_core::elevate::run_elevated_and_wait(&args);
            let _ = std::fs::remove_file(&index_file);
            panic!("{}", std::fs::read_to_string(&out).unwrap_or_else(|_| "pas de résultat".into()));
        }
        let mut log = String::new();
        let find = || crate::adapters::read_all(&Native).into_iter().find(|a| a.index == index).expect("carte");
        let a = find();
        log += &format!("avant: dhcp4={:?} v4={:?} gw={:?} dns={:?}\n", a.dhcp4, a.ipv4, a.gateways, a.dns);
        let mut p = Profile::default();
        p.ipv4 = IpConfig { mode: Mode::Static, address: "10.255.77.10".into(), prefix: 24, gateway: "10.255.77.1".into(), dns: vec!["10.255.77.53".into(), "9.9.9.9".into()] };
        p.ipv6 = IpConfig { mode: Mode::Static, address: "fd00:77::10".into(), prefix: 64, gateway: "fd00:77::1".into(), dns: vec!["fd00:77::53".into()] };
        let r = execute(&Native.plan_apply(&a, &p).unwrap());
        log += &format!("fixe: {r:?}\n");
        std::thread::sleep(std::time::Duration::from_secs(2));
        let b = find();
        log += &format!("après fixe: dhcp4={:?} v4={:?} v6={:?} gw={:?} dns={:?}\n", b.dhcp4, b.ipv4, b.ipv6, b.gateways, b.dns);
        let r2 = execute(&Native.plan_reset_dhcp(&b).unwrap());
        log += &format!("dhcp: {r2:?}\n");
        std::thread::sleep(std::time::Duration::from_secs(2));
        let c = find();
        log += &format!("après dhcp: dhcp4={:?} v4={:?} v6={:?} gw={:?} dns={:?}\n", c.dhcp4, c.ipv4, c.ipv6, c.gateways, c.dns);
        std::fs::write(&out, &log).unwrap();
    }
}
