//! Lecture des cartes réseau : `netdev` (comme Rusty Share) pour l'identité, l'état et les
//! adresses ; le backend de la plateforme complète avec DHCP, DNS et passerelles.

use crate::backend::{self, NetBackend};
use crate::kind::{self, KindHints};
use crate::model::{Adapter, Addr};
use std::net::IpAddr;

/// Identifiant utilisé dans les commandes : le nom convivial (« Ethernet ») sous Windows,
/// où `netsh` ne connaît pas le nom technique ; le nom d'interface (« eth0 ») ailleurs.
fn adapter_id(i: &netdev::Interface) -> String {
    if cfg!(windows) {
        i.friendly_name.clone().filter(|n| !n.is_empty()).unwrap_or_else(|| i.name.clone())
    } else {
        i.name.clone()
    }
}

/// Toutes les cartes (hors bouclage), triées : actives d'abord, puis par nom.
pub fn read_all(backend: &dyn NetBackend) -> Vec<Adapter> {
    let mut list: Vec<Adapter> = netdev::get_interfaces()
        .into_iter()
        .filter(|i| !i.is_loopback())
        .map(|i| {
            let mut gateways: Vec<IpAddr> = vec![];
            if let Some(g) = &i.gateway {
                gateways.extend(g.ipv4.iter().map(|a| IpAddr::V4(*a)));
                gateways.extend(g.ipv6.iter().map(|a| IpAddr::V6(*a)));
            }
            Adapter {
                id: adapter_id(&i),
                description: i.description.clone().unwrap_or_default(),
                mac: i.mac_addr.map(|m| m.to_string()).unwrap_or_default(),
                up: i.is_up(),
                index: i.index,
                if_name: i.name.clone(),
                hints: KindHints { if_type: Some(i.if_type.clone()), tun: i.is_tun(), ..KindHints::default() },
                ipv4: i.ipv4.iter().map(|n| Addr { ip: n.addr(), prefix: n.prefix_len() }).collect(),
                ipv6: i.ipv6.iter().map(|n| Addr { ip: n.addr(), prefix: n.prefix_len() }).collect(),
                gateways,
                dns: i.dns_servers.clone(),
                ..Adapter::default()
            }
        })
        .collect();
    backend::merge_extras(&mut list, &backend.read_extras());
    for a in &mut list {
        a.kind = kind::classify(&a.hints, &a.id, &a.description);
    }
    list.sort_by(|a, b| b.is_connected().cmp(&a.is_connected()).then_with(|| a.id.to_lowercase().cmp(&b.id.to_lowercase())));
    list
}

/// Carte visée par un profil : par identifiant, sinon par adresse MAC si une seule carte
/// correspond (carte renommée par le système).
pub fn find_for_profile<'a>(adapters: &'a [Adapter], id: &str, mac: &str) -> Option<&'a Adapter> {
    adapters.iter().find(|a| a.id == id).or_else(|| {
        if mac.is_empty() {
            return None;
        }
        let mut by_mac = adapters.iter().filter(|a| a.mac.eq_ignore_ascii_case(mac));
        let first = by_mac.next()?;
        by_mac.next().is_none().then_some(first)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(id: &str, mac: &str) -> Adapter {
        Adapter { id: id.into(), mac: mac.into(), ..Adapter::default() }
    }

    #[test]
    fn profile_adapter_lookup() {
        let list = vec![a("eth0", "AA:BB:CC:00:00:01"), a("eth1", "AA:BB:CC:00:00:02")];
        assert_eq!(find_for_profile(&list, "eth1", "").unwrap().id, "eth1");
        // Renommée : retrouvée par la MAC.
        assert_eq!(find_for_profile(&list, "enp3s0", "aa:bb:cc:00:00:02").unwrap().id, "eth1");
        assert!(find_for_profile(&list, "enp3s0", "").is_none());
    }

    #[test]
    fn ambiguous_mac_is_not_guessed() {
        let list = vec![a("a", "AA:BB:CC:00:00:01"), a("b", "AA:BB:CC:00:00:01")];
        assert!(find_for_profile(&list, "zzz", "AA:BB:CC:00:00:01").is_none());
    }
}
