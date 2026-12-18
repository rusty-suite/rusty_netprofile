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
        Op::RenewDhcp4 { release } => renew_dhcp4(index, *release),
        Op::FlushDns => flush_dns(),
        Op::Restart => restart(index),
        // Forwarding : 0 = désactivé, 1 = activé.
        Op::Forwarding { family, on } => set_interface(index, *family, "Forwarding", VARIANT::from(u8::from(*on))),
        Op::Rename(name) => rename(index, name),
    }
}

/// Renomme la connexion : méthode `Rename(NewName)` de `MSFT_NetAdapter`.
fn rename(index: u32, name: &str) -> Result<(), String> {
    let con = connect(false)?;
    let path = paths(&con, &format!("SELECT * FROM MSFT_NetAdapter WHERE InterfaceIndex={index}")).into_iter().next().ok_or_else(|| format!("carte {index} introuvable"))?;
    let mut p: HashMap<String, Variant> = HashMap::new();
    p.insert("NewName".into(), Variant::String(name.to_owned()));
    let out = con.exec_method_native_wrapper("MSFT_NetAdapter", &path, "Rename", p).map_err(|e| format!("MSFT_NetAdapter.Rename : {e}"))?;
    match out.and_then(|o| o.get_property("ReturnValue").ok()) {
        Some(Variant::UI4(0)) | Some(Variant::I4(0)) | None => Ok(()),
        Some(v) => Err(format!("MSFT_NetAdapter.Rename : {v:?}")),
    }
}

/// Désactive puis réactive la carte : méthodes `Disable` / `Enable` de `MSFT_NetAdapter`
/// (comme `Restart-NetAdapter`). La réactivation est tentée même si la désactivation a
/// échoué, pour ne jamais laisser la carte coupée.
fn restart(index: u32) -> Result<(), String> {
    let con = connect(false)?;
    let path = paths(&con, &format!("SELECT * FROM MSFT_NetAdapter WHERE InterfaceIndex={index}")).into_iter().next().ok_or_else(|| format!("carte {index} introuvable"))?;
    let call = |method: &str| -> Result<(), String> {
        let out = con.exec_method_native_wrapper("MSFT_NetAdapter", &path, method, HashMap::new()).map_err(|e| format!("MSFT_NetAdapter.{method} : {e}"))?;
        match out.and_then(|o| o.get_property("ReturnValue").ok()) {
            Some(Variant::UI4(0)) | Some(Variant::I4(0)) | None => Ok(()),
            Some(v) => Err(format!("MSFT_NetAdapter.{method} : {v:?}")),
        }
    };
    let disabled = call("Disable");
    // Le pilote a besoin d'un instant pour s'arrêter avant d'être relancé.
    std::thread::sleep(std::time::Duration::from_secs(2));
    let enabled = call("Enable");
    disabled.and(enabled)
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

/// Adresse fixe, puis passerelle : `MSFT_NetIPAddress.Create` et `MSFT_NetRoute.Create`,
/// comme `New-NetIPAddress` et `New-NetRoute`.
///
/// Les deux sont séparées : créées ensemble, la création échoue entière dès que la route
/// par défaut existe déjà (route laissée par le DHCP sur le même réseau, qui disparaît un
/// instant plus tard), alors que l'adresse, elle, est bien posée. Une adresse ou une route
/// déjà présente, identique, n'est pas une erreur.
fn add_address(index: u32, f: Family, address: &str, prefix: u8, gateway: Option<&str>) -> Result<(), String> {
    let con = connect(false)?;
    // Types attendus par WMI : uint32 et uint16 en entier signé 32 bits, uint8 tel quel.
    let mut p: HashMap<String, Variant> = HashMap::new();
    p.insert("InterfaceIndex".into(), Variant::I4(index as i32));
    p.insert("AddressFamily".into(), Variant::I4(af(f) as i32));
    p.insert("IPAddress".into(), Variant::String(address.to_owned()));
    p.insert("PrefixLength".into(), Variant::UI1(prefix));
    let created = create(&con, "MSFT_NetIPAddress", p);
    if let Err(e) = created {
        if !has_address(&con, index, f, address, prefix) {
            return Err(e);
        }
        log::info!("Adresse {address}/{prefix} déjà présente : gardée");
    }
    let Some(gw) = gateway else { return Ok(()) };
    let dest = if f == Family::V4 { "0.0.0.0/0" } else { "::/0" };
    if has_route(&con, index, dest, gw) {
        return Ok(());
    }
    let mut r: HashMap<String, Variant> = HashMap::new();
    r.insert("InterfaceIndex".into(), Variant::I4(index as i32));
    r.insert("AddressFamily".into(), Variant::I4(af(f) as i32));
    r.insert("DestinationPrefix".into(), Variant::String(dest.to_owned()));
    r.insert("NextHop".into(), Variant::String(gw.to_owned()));
    match create(&con, "MSFT_NetRoute", r) {
        Ok(()) => Ok(()),
        // Course avec la route DHCP qui s'efface : relue avant de conclure.
        Err(_) if has_route(&con, index, dest, gw) => Ok(()),
        Err(e) => Err(e),
    }
}

/// Méthode statique `Create` d'une classe NetTCPIP ; code de retour 0 = réussi.
fn create(con: &WMIConnection, class: &str, params: HashMap<String, Variant>) -> Result<(), String> {
    let out = con.exec_method_native_wrapper(class, class, "Create", params).map_err(|e| format!("{class}.Create : {e}"))?;
    match out.and_then(|o| o.get_property("ReturnValue").ok()) {
        Some(Variant::UI4(0)) | Some(Variant::I4(0)) | None => Ok(()),
        Some(v) => Err(format!("{class}.Create : {v:?}")),
    }
}

#[derive(Deserialize)]
#[allow(non_snake_case)]
struct AddrRow {
    IPAddress: String,
    PrefixLength: Option<u8>,
}

fn has_address(con: &WMIConnection, index: u32, f: Family, address: &str, prefix: u8) -> bool {
    let wql = format!("SELECT IPAddress, PrefixLength FROM MSFT_NetIPAddress WHERE InterfaceIndex={index} AND AddressFamily={}", af(f));
    con.raw_query::<AddrRow>(&wql).unwrap_or_default().iter().any(|a| a.IPAddress == address && a.PrefixLength == Some(prefix))
}

fn has_route(con: &WMIConnection, index: u32, dest: &str, hop: &str) -> bool {
    let wql = format!("SELECT * FROM MSFT_NetRoute WHERE InterfaceIndex={index} AND DestinationPrefix='{dest}'");
    con.raw_query::<RouteRow>(&wql).unwrap_or_default().iter().any(|r| r.NextHop.as_deref() == Some(hop))
}

/// Libère (si demandé) puis renouvelle le bail DHCP IPv4 de la carte : API IP Helper,
/// comme `ipconfig /release` et `/renew`. Peut attendre la réponse du serveur.
fn renew_dhcp4(index: u32, release: bool) -> Result<(), String> {
    use windows_sys::Win32::NetworkManagement::IpHelper::{GetInterfaceInfo, IpReleaseAddress, IpRenewAddress, IP_ADAPTER_INDEX_MAP, IP_INTERFACE_INFO};
    const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
    // SAFETY : tampon dimensionné par un premier appel, aligné sur u64, lu dans ses bornes.
    unsafe {
        let mut len = 0u32;
        let r = GetInterfaceInfo(std::ptr::null_mut(), &mut len);
        if r != ERROR_INSUFFICIENT_BUFFER || len == 0 {
            return Err(format!("GetInterfaceInfo : {r}"));
        }
        let mut buf = vec![0u64; (len as usize).div_ceil(8)];
        let info = buf.as_mut_ptr().cast::<IP_INTERFACE_INFO>();
        let r = GetInterfaceInfo(info, &mut len);
        if r != 0 {
            return Err(format!("GetInterfaceInfo : {r}"));
        }
        let count = (*info).NumAdapters.max(0) as usize;
        let maps = std::slice::from_raw_parts((*info).Adapter.as_ptr(), count);
        let map: &IP_ADAPTER_INDEX_MAP = maps.iter().find(|m| m.Index == index).ok_or_else(|| format!("interface {index} sans DHCP IPv4"))?;
        if release {
            // Sans bail en cours, la libération échoue : seul le renouvellement compte.
            let r = IpReleaseAddress(map);
            if r != 0 {
                log::info!("IpReleaseAddress : {r}");
            }
        }
        match IpRenewAddress(map) {
            0 => Ok(()),
            e => Err(std::io::Error::from_raw_os_error(e as i32).to_string()),
        }
    }
}

/// Vide le cache du client DNS de Windows (comme `ipconfig /flushdns`).
fn flush_dns() -> Result<(), String> {
    #[link(name = "dnsapi")]
    extern "system" {
        fn DnsFlushResolverCache() -> i32;
    }
    // SAFETY : fonction sans paramètre de dnsapi.dll.
    if unsafe { DnsFlushResolverCache() } != 0 {
        Ok(())
    } else {
        Err("DnsFlushResolverCache".into())
    }
}

#[derive(Deserialize)]
#[allow(non_snake_case)]
struct DnsRow {
    ServerAddresses: Option<Vec<String>>,
}

#[derive(Deserialize)]
#[allow(non_snake_case)]
struct DhcpRow {
    Dhcp: Option<u32>,
}

/// Configuration réelle de la carte (vérification après application).
pub fn read_state(index: u32) -> Option<super::state::IfaceState> {
    let con = connect(false).ok()?;
    let mut s = super::state::IfaceState::default();
    let wql = format!("SELECT IPAddress, PrefixLength FROM MSFT_NetIPAddress WHERE InterfaceIndex={index}");
    for a in con.raw_query::<AddrRow>(&wql).ok()? {
        // Adresse IPv6 suivie de « %zone » : retirée avant lecture.
        if let (Ok(ip), Some(p)) = (a.IPAddress.split('%').next().unwrap_or("").parse(), a.PrefixLength) {
            s.addresses.push((ip, p));
        }
    }
    let wql = format!("SELECT * FROM MSFT_NetRoute WHERE InterfaceIndex={index} AND (DestinationPrefix='0.0.0.0/0' OR DestinationPrefix='::/0')");
    s.gateways = con.raw_query::<RouteRow>(&wql).unwrap_or_default().into_iter().filter_map(|r| r.NextHop?.parse().ok()).filter(|ip: &std::net::IpAddr| !ip.is_unspecified()).collect();
    let wql = format!("SELECT ServerAddresses FROM MSFT_DNSClientServerAddress WHERE InterfaceIndex={index}");
    s.dns = con.raw_query::<DnsRow>(&wql).unwrap_or_default().into_iter().flat_map(|d| d.ServerAddresses.unwrap_or_default()).filter_map(|d| d.parse().ok()).collect();
    let wql = format!("SELECT Dhcp FROM MSFT_NetIPInterface WHERE InterfaceIndex={index} AND AddressFamily=2");
    s.dhcp4 = con.raw_query::<DhcpRow>(&wql).unwrap_or_default().first().and_then(|d| d.Dhcp).map(|d| d == 1);
    Some(s)
}

/// Détails de la carte : bail DHCP (`GetAdaptersInfo`), vitesse, MTU et suffixe DNS
/// (`GetAdaptersAddresses`).
pub fn details(index: u32) -> super::Details {
    let mut d = super::Details::default();
    lease_details(index, &mut d);
    link_details(index, &mut d);
    d
}

fn lease_details(index: u32, d: &mut super::Details) {
    use windows_sys::Win32::NetworkManagement::IpHelper::{GetAdaptersInfo, IP_ADAPTER_INFO};
    // SAFETY : liste chaînée dans un tampon dimensionné par un premier appel ; parcours en
    // suivant `Next` sans sortir du tampon.
    unsafe {
        let mut len = 0u32;
        GetAdaptersInfo(std::ptr::null_mut(), &mut len);
        if len == 0 {
            return;
        }
        let mut buf = vec![0u64; (len as usize).div_ceil(8)];
        let first = buf.as_mut_ptr().cast::<IP_ADAPTER_INFO>();
        if GetAdaptersInfo(first, &mut len) != 0 {
            return;
        }
        let mut p = first;
        while !p.is_null() {
            let a = &*p;
            if a.Index == index {
                if a.DhcpEnabled != 0 {
                    let server = std::ffi::CStr::from_ptr(a.DhcpServer.IpAddress.String.as_ptr().cast()).to_string_lossy().into_owned();
                    d.dhcp_server = Some(server).filter(|s| !s.is_empty() && s != "0.0.0.0" && s != "255.255.255.255");
                    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|t| t.as_secs() as i64).unwrap_or(0);
                    if a.LeaseObtained > 0 {
                        d.lease_age = Some((now - a.LeaseObtained).max(0) as u64);
                    }
                    if a.LeaseExpires > 0 {
                        d.lease_left = Some(a.LeaseExpires - now);
                    }
                }
                return;
            }
            p = a.Next;
        }
    }
}

fn link_details(index: u32, d: &mut super::Details) {
    use windows_sys::Win32::NetworkManagement::IpHelper::{GetAdaptersAddresses, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_MULTICAST, IP_ADAPTER_ADDRESSES_LH};
    use windows_sys::Win32::Networking::WinSock::AF_UNSPEC;
    // SAFETY : comme `lease_details` ; les chaînes UTF-16 lues jusqu'à leur zéro final.
    unsafe {
        let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST;
        let mut len = 16 * 1024u32;
        let mut buf = vec![0u64; (len as usize).div_ceil(8)];
        let mut r = GetAdaptersAddresses(u32::from(AF_UNSPEC), flags, std::ptr::null(), buf.as_mut_ptr().cast(), &mut len);
        if r == 111 {
            // ERROR_BUFFER_OVERFLOW : taille demandée par le système.
            buf = vec![0u64; (len as usize).div_ceil(8)];
            r = GetAdaptersAddresses(u32::from(AF_UNSPEC), flags, std::ptr::null(), buf.as_mut_ptr().cast(), &mut len);
        }
        if r != 0 {
            return;
        }
        let mut p = buf.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        while !p.is_null() {
            let a = &*p;
            if a.Anonymous1.Anonymous.IfIndex == index {
                let speed = a.TransmitLinkSpeed;
                d.speed = (speed != 0 && speed != u64::MAX).then_some(speed);
                d.mtu = (a.Mtu != 0 && a.Mtu != u32::MAX).then_some(a.Mtu);
                if !a.DnsSuffix.is_null() {
                    let mut n = 0;
                    while *a.DnsSuffix.add(n) != 0 {
                        n += 1;
                    }
                    let s = String::from_utf16_lossy(std::slice::from_raw_parts(a.DnsSuffix, n));
                    d.dns_suffix = Some(s).filter(|s| !s.is_empty());
                }
                return;
            }
            p = a.Next;
        }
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
    Forwarding: Option<u32>,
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
    for i in con.raw_query::<IpInterface>("SELECT InterfaceAlias, AddressFamily, Dhcp, Forwarding FROM MSFT_NetIPInterface").unwrap_or_default() {
        let fwd = i.Forwarding.map(|f| f.to_string()).unwrap_or_default();
        out += &format!("I\t{}\t{}\t{}\t{fwd}\n", i.InterfaceAlias, i.AddressFamily, i.Dhcp.unwrap_or(0));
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
    /// Machine réelle : la carte qui porte la route par défaut a une adresse, une passerelle
    /// et des détails lisibles (vitesse, MTU). Aucune valeur affichée.
    #[test]
    fn real_state_and_details_of_the_main_card() {
        let adapters = crate::adapters::read_all(&super::super::windows::Native);
        let Some(main) = adapters.iter().find(|a| a.is_connected() && !a.gateways.is_empty()) else {
            eprintln!("aucune carte connectée avec passerelle : test sauté");
            return;
        };
        let s = read_state(main.index).expect("état lisible");
        assert!(!s.addresses.is_empty(), "adresses");
        assert!(!s.gateways.is_empty(), "passerelle");
        assert!(s.dhcp4.is_some(), "mode DHCP connu");
        let d = details(main.index);
        assert!(d.mtu.is_some(), "MTU lu");
        assert!(d.speed.is_some(), "vitesse lue");
        if s.dhcp4 == Some(true) {
            assert!(d.lease_left.is_some(), "bail DHCP lu");
        }
    }

    #[test]
    fn real_read_finds_interfaces() {
        let text = read_lines();
        let x = super::super::windows::parse_extras(&text);
        assert!(!x.is_empty(), "aucune carte lue");
        assert!(x.iter().any(|e| e.dhcp4.is_some()));
        assert!(x.iter().any(|e| e.connected.is_some()));
        assert!(x.iter().any(|e| e.forwarding.is_some()), "routage des cartes lu");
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
