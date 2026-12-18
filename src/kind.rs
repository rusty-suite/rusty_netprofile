//! Type d'une carte réseau (Ethernet, Wi-Fi, Bluetooth, virtuelle, VPN…).
//!
//! Aucun signal n'est fiable seul : `netdev` confond souvent Bluetooth (PAN) et Ethernet
//! (les deux sont du 802.3 pour le système). On croise donc le type `netdev`, le nom et la
//! description, puis les indices propres à la plateforme (`PhysicalMediaType` de Windows,
//! type NetworkManager, `/sys/class/net/<if>/type` et `DEVTYPE` de Linux). La décision est
//! une fonction pure (`classify`) pour être testée sans toucher au système.

use netdev::interface::InterfaceType;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AdapterKind {
    Ethernet,
    Wifi,
    Bluetooth,
    /// Carte d'hyperviseur, pont, conteneur (Hyper-V, VMware, docker0, veth…).
    Virtual,
    /// Tunnel / VPN (TAP, WireGuard, PPP…).
    Vpn,
    #[default]
    Other,
}

impl AdapterKind {
    /// Clé de langue du libellé.
    pub fn label_key(self) -> &'static str {
        match self {
            AdapterKind::Ethernet => "kind.ethernet",
            AdapterKind::Wifi => "kind.wifi",
            AdapterKind::Bluetooth => "kind.bluetooth",
            AdapterKind::Virtual => "kind.virtual",
            AdapterKind::Vpn => "kind.vpn",
            AdapterKind::Other => "kind.other",
        }
    }

    /// Icône du catalogue du kit (Phosphor direct pour ce qui n'y figure pas encore).
    pub fn icon(self) -> &'static str {
        use rusty_ui::icons;
        match self {
            AdapterKind::Ethernet => icons::ETHERNET,
            AdapterKind::Wifi => icons::ROUTER,
            AdapterKind::Bluetooth => icons::phosphor::BLUETOOTH,
            AdapterKind::Virtual => icons::phosphor::CUBE,
            AdapterKind::Vpn => icons::VPN,
            AdapterKind::Other => icons::NETWORK,
        }
    }

    pub fn is_bluetooth(self) -> bool {
        self == AdapterKind::Bluetooth
    }

    /// Cartes masquées par le réglage « cartes virtuelles et VPN ».
    pub fn is_virtual_like(self) -> bool {
        matches!(self, AdapterKind::Virtual | AdapterKind::Vpn)
    }
}

/// Indices fournis par le backend de la plateforme (tous facultatifs).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KindHints {
    /// Windows : `PhysicalMediaType` (« 802.3 », « Native 802.11 », « Bluetooth »…).
    pub media: Option<String>,
    /// Linux : type NetworkManager (« ethernet », « wifi », « bluetooth », « tun »…).
    pub nm_type: Option<String>,
    /// Linux : `/sys/class/net/<if>/type` (valeur ARPHRD).
    pub sys_type: Option<u32>,
    /// Linux : `DEVTYPE` de `uevent` (« wlan », « bluetooth », « bridge »…).
    pub devtype: Option<String>,
    /// La carte est un matériel réel (Windows : `HardwareInterface` ; Linux : `device/`).
    pub hardware: Option<bool>,
    /// Type donné par `netdev` (peu précis : le Bluetooth y apparaît comme Ethernet).
    pub if_type: Option<InterfaceType>,
    /// Interface de type tun/tap d'après les drapeaux de `netdev`.
    pub tun: bool,
}

fn has_any(text: &str, words: &[&str]) -> bool {
    let t = text.to_lowercase();
    words.iter().any(|w| t.contains(w))
}

/// Valeurs ARPHRD de `/sys/class/net/<if>/type`.
const ARPHRD_ETHER: u32 = 1;
const ARPHRD_PPP: u32 = 512;
const ARPHRD_TUNNEL: u32 = 768;
const ARPHRD_SIT: u32 = 776;
const ARPHRD_IEEE80211: u32 = 801;
const ARPHRD_NONE: u32 = 65534;

/// Détermine le type d'une carte. Ordre voulu : le Bluetooth d'abord (il se présente comme
/// de l'Ethernet), puis VPN, Wi-Fi, virtuel, Ethernet.
pub fn classify(h: &KindHints, name: &str, description: &str) -> AdapterKind {
    let (if_type, tun) = (h.if_type.as_ref(), h.tun);
    let media = h.media.as_deref().unwrap_or("");
    let nm = h.nm_type.as_deref().unwrap_or("");
    let dev = h.devtype.as_deref().unwrap_or("");
    // Le nom d'une carte se renomme (par l'utilisateur, dans le système) : quand le système
    // dit si la carte est un matériel réel, seule la description (nom du pilote, que
    // l'utilisateur ne change pas) sert d'indice ; renommer une carte ne change jamais son
    // type. Sans cette information, le nom aide en dernier recours.
    let text = if h.hardware.is_some() { description.to_owned() } else { format!("{name} {description}") };

    // `bnepN` : interface PAN du noyau Linux.
    if has_any(media, &["bluetooth"]) || nm == "bluetooth" || dev == "bluetooth" || has_any(&text, &["bluetooth"]) || name.starts_with("bnep") {
        return AdapterKind::Bluetooth;
    }
    let vpn_type = matches!(if_type, Some(InterfaceType::Ppp | InterfaceType::Tunnel));
    if tun
        || vpn_type
        || matches!(nm, "tun" | "wireguard" | "ppp" | "vpn" | "ip-tunnel")
        || matches!(h.sys_type, Some(ARPHRD_PPP | ARPHRD_TUNNEL | ARPHRD_SIT | ARPHRD_NONE))
        || has_any(&text, &["tap-windows", "wintun", "wireguard", "openvpn", "vpn", "tailscale", "zerotier", "wan miniport"])
        || name.starts_with("tun")
        || name.starts_with("wg")
    {
        return AdapterKind::Vpn;
    }
    // Wi-Fi testé avant « virtuel » : « Microsoft Wi-Fi Direct Virtual Adapter » reste du Wi-Fi.
    let wifi = has_any(media, &["802.11", "wireless lan"])
        || nm == "wifi"
        || dev == "wlan"
        || h.sys_type == Some(ARPHRD_IEEE80211)
        || matches!(if_type, Some(InterfaceType::Wireless80211))
        || has_any(&text, &["wi-fi", "wifi", "wireless"]);
    if wifi {
        return AdapterKind::Wifi;
    }
    let virtual_name = has_any(&text, &["hyper-v", "vmware", "virtualbox", "virtual", "vethernet", "docker", "veth"])
        || (h.hardware.is_none() && ["docker", "veth", "br-", "virbr", "vmnet", "vboxnet"].iter().any(|p| name.starts_with(p)));
    if virtual_name
        || matches!(dev, "bridge" | "vlan" | "bond")
        || matches!(nm, "bridge" | "bond" | "vlan" | "veth" | "dummy")
        || h.hardware == Some(false)
    {
        return AdapterKind::Virtual;
    }
    let eth = h.sys_type == Some(ARPHRD_ETHER)
        || nm == "ethernet"
        || has_any(media, &["802.3"])
        || matches!(
            if_type,
            Some(InterfaceType::Ethernet | InterfaceType::GigabitEthernet | InterfaceType::FastEthernetT | InterfaceType::FastEthernetFx | InterfaceType::Ethernet3Megabit)
        );
    if eth { AdapterKind::Ethernet } else { AdapterKind::Other }
}

/// Valeur `DEVTYPE=` du contenu d'un fichier `uevent`.
pub fn parse_devtype(uevent: &str) -> Option<String> {
    uevent.lines().find_map(|l| l.strip_prefix("DEVTYPE=")).map(|v| v.trim().to_owned())
}

/// Type NetworkManager de chaque appareil : sortie de `nmcli -t -f DEVICE,TYPE device`.
pub fn parse_nm_types(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|l| {
            // Le nom d'appareil ne contient pas de « : » (sinon il serait échappé en `\:`).
            let (dev, ty) = l.split_once(':')?;
            (!dev.is_empty() && !ty.is_empty()).then(|| (dev.to_owned(), ty.trim().to_owned()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(mut h: KindHints, name: &str, desc: &str, t: Option<InterfaceType>) -> AdapterKind {
        h.if_type = t;
        classify(&h, name, desc)
    }

    #[test]
    fn windows_bluetooth_pan_is_not_ethernet() {
        // netdev le voit comme Ethernet ; PhysicalMediaType et la description le démasquent.
        let h = KindHints { media: Some("Bluetooth".into()), ..KindHints::default() };
        assert_eq!(kind(h, "Connexion", "Device", Some(InterfaceType::Ethernet)), AdapterKind::Bluetooth);
        let desc = "Bluetooth Device (Personal Area Network)";
        assert_eq!(kind(KindHints::default(), "Bluetooth Network Connection", desc, Some(InterfaceType::Ethernet)), AdapterKind::Bluetooth);
    }

    #[test]
    fn renaming_a_card_never_changes_its_type() {
        // Carte Ethernet réelle renommée « Virtual VPN Wi-Fi » par l'utilisateur.
        let eth = KindHints { media: Some("802.3".into()), hardware: Some(true), ..KindHints::default() };
        assert_eq!(kind(eth, "Virtual VPN Wi-Fi", "Realtek PCIe GbE Family Controller", Some(InterfaceType::Ethernet)), AdapterKind::Ethernet);
        // Carte VMware renommée « Bureau » : reste virtuelle (pas de matériel réel).
        let vm = KindHints { media: Some("802.3".into()), hardware: Some(false), ..KindHints::default() };
        assert_eq!(kind(vm, "Bureau", "VMware Virtual Ethernet Adapter for VMnet1", Some(InterfaceType::Ethernet)), AdapterKind::Virtual);
    }

    #[test]
    fn windows_media_types() {
        let wifi = KindHints { media: Some("Native 802.11".into()), hardware: Some(true), ..KindHints::default() };
        assert_eq!(kind(wifi, "Wi-Fi", "Intel(R) Wi-Fi 6 AX201", Some(InterfaceType::Wireless80211)), AdapterKind::Wifi);
        let eth = KindHints { media: Some("802.3".into()), hardware: Some(true), ..KindHints::default() };
        assert_eq!(kind(eth, "Ethernet", "Realtek PCIe GbE Family Controller", Some(InterfaceType::Ethernet)), AdapterKind::Ethernet);
        let soft = KindHints { media: Some("802.3".into()), hardware: Some(false), ..KindHints::default() };
        assert_eq!(kind(soft.clone(), "vEthernet (Default Switch)", "Hyper-V Virtual Ethernet Adapter", Some(InterfaceType::Ethernet)), AdapterKind::Virtual);
        assert_eq!(kind(soft, "Ethernet 3", "TAP-Windows Adapter V9", Some(InterfaceType::Ethernet)), AdapterKind::Vpn);
        let direct = KindHints { media: Some("Native 802.11".into()), ..KindHints::default() };
        assert_eq!(kind(direct, "Wi-Fi 2", "Microsoft Wi-Fi Direct Virtual Adapter", None), AdapterKind::Wifi);
    }

    #[test]
    fn linux_signals() {
        let sys = |t| KindHints { sys_type: Some(t), hardware: Some(true), ..KindHints::default() };
        assert_eq!(kind(sys(1), "enp3s0", "", None), AdapterKind::Ethernet);
        assert_eq!(kind(sys(801), "wlp2s0", "", None), AdapterKind::Wifi);
        assert_eq!(kind(sys(512), "ppp0", "", None), AdapterKind::Vpn);
        let wlan = KindHints { devtype: Some("wlan".into()), ..KindHints::default() };
        assert_eq!(kind(wlan, "wlan0", "", None), AdapterKind::Wifi);
        let bt = KindHints { devtype: Some("bluetooth".into()), sys_type: Some(1), ..KindHints::default() };
        assert_eq!(kind(bt, "xyz0", "", None), AdapterKind::Bluetooth);
        assert_eq!(kind(KindHints { sys_type: Some(1), ..KindHints::default() }, "bnep0", "", None), AdapterKind::Bluetooth);
        let br = KindHints { devtype: Some("bridge".into()), sys_type: Some(1), ..KindHints::default() };
        assert_eq!(kind(br, "br0", "", None), AdapterKind::Virtual);
        let docker = KindHints { sys_type: Some(1), hardware: Some(false), ..KindHints::default() };
        assert_eq!(kind(docker, "docker0", "", None), AdapterKind::Virtual);
        let nm = |t: &str| KindHints { nm_type: Some(t.into()), ..KindHints::default() };
        assert_eq!(kind(nm("wireguard"), "wg0", "", None), AdapterKind::Vpn);
        assert_eq!(kind(nm("bluetooth"), "aa", "", None), AdapterKind::Bluetooth);
        assert_eq!(classify(&KindHints { tun: true, ..KindHints::default() }, "foo0", ""), AdapterKind::Vpn);
        assert_eq!(kind(KindHints::default(), "x", "", None), AdapterKind::Other);
    }

    #[test]
    fn parses_uevent_and_nm_types() {
        assert_eq!(parse_devtype("INTERFACE=bnep0\nDEVTYPE=bluetooth\nIFINDEX=5\n").as_deref(), Some("bluetooth"));
        assert_eq!(parse_devtype("INTERFACE=eth0\nIFINDEX=2\n"), None);
        let t = parse_nm_types("wlp2s0:wifi\nenp3s0:ethernet\nbnep0:bluetooth\nlo:loopback\n");
        assert_eq!(t.len(), 4);
        assert_eq!(t[2], ("bnep0".to_owned(), "bluetooth".to_owned()));
    }
}
