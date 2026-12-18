//! Communications d'une carte : connexions TCP et ports UDP dont l'adresse locale est une
//! adresse de la carte, avec le programme qui les utilise (vue détaillée du trafic).
//!
//! Lecture seule, sans lancer de programme : `GetExtendedTcpTable` / `GetExtendedUdpTable`
//! et la liste des processus (`CreateToolhelp32Snapshot`) sous Windows ; `/proc/net/tcp*`,
//! `/proc/net/udp*` et `/proc/<pid>/fd` sous Linux (les programmes d'autres comptes n'y
//! sont nommés qu'avec les droits root). Les analyses de texte et d'octets sont pures et
//! testées partout.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

/// Une communication.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conn {
    pub proto: &'static str,
    pub local: SocketAddr,
    /// `None` pour un port en écoute ou un port UDP.
    pub remote: Option<SocketAddr>,
    /// État TCP (« ESTABLISHED », « LISTEN »…) ; vide pour UDP.
    pub state: &'static str,
    pub pid: u32,
    pub process: String,
}

/// États TCP de Windows (`MIB_TCP_STATE`, 1 à 12).
// Lu seulement par le code d'une plateforme (testé partout).
#[cfg_attr(not(windows), allow(dead_code))]
pub fn win_tcp_state(v: u32) -> &'static str {
    match v {
        1 => "CLOSED",
        2 => "LISTEN",
        3 => "SYN_SENT",
        4 => "SYN_RCVD",
        5 => "ESTABLISHED",
        6 => "FIN_WAIT1",
        7 => "FIN_WAIT2",
        8 => "CLOSE_WAIT",
        9 => "CLOSING",
        10 => "LAST_ACK",
        11 => "TIME_WAIT",
        12 => "DELETE_TCB",
        _ => "?",
    }
}

/// États TCP de Linux (`/proc/net/tcp`, colonne `st` en hexadécimal).
// Lu seulement par le code d'une plateforme (testé partout).
#[cfg_attr(windows, allow(dead_code))]
pub fn linux_tcp_state(v: u32) -> &'static str {
    match v {
        0x01 => "ESTABLISHED",
        0x02 => "SYN_SENT",
        0x03 => "SYN_RCVD",
        0x04 => "FIN_WAIT1",
        0x05 => "FIN_WAIT2",
        0x06 => "TIME_WAIT",
        0x07 => "CLOSED",
        0x08 => "CLOSE_WAIT",
        0x09 => "LAST_ACK",
        0x0A => "LISTEN",
        0x0B => "CLOSING",
        _ => "?",
    }
}

/// Port d'une table Windows : 16 bits utiles, en ordre réseau.
// Lu seulement par le code d'une plateforme (testé partout).
#[cfg_attr(not(windows), allow(dead_code))]
pub fn win_port(v: u32) -> u16 {
    (v as u16).swap_bytes()
}

/// Adresse « hôte:port » de `/proc/net/*` : IPv4 sur 8 chiffres hexadécimaux (ordre de la
/// machine, petit-boutiste), IPv6 sur 32 (quatre mots de 32 bits petit-boutistes).
// Lu seulement par le code d'une plateforme (testé partout).
#[cfg_attr(windows, allow(dead_code))]
pub fn parse_proc_addr(field: &str) -> Option<SocketAddr> {
    let (host, port) = field.split_once(':')?;
    let port = u16::from_str_radix(port, 16).ok()?;
    let ip = match host.len() {
        8 => IpAddr::V4(Ipv4Addr::from(u32::from_str_radix(host, 16).ok()?.to_le_bytes())),
        32 => {
            let mut bytes = [0u8; 16];
            for w in 0..4 {
                let word = u32::from_str_radix(&host[w * 8..w * 8 + 8], 16).ok()?;
                bytes[w * 4..w * 4 + 4].copy_from_slice(&word.to_le_bytes());
            }
            IpAddr::V6(Ipv6Addr::from(bytes))
        }
        _ => return None,
    };
    Some(SocketAddr::new(ip, port))
}

/// Ligne de `/proc/net/tcp` ou `udp` : (local, distant, état brut, inode du socket).
// Lu seulement par le code d'une plateforme (testé partout).
#[cfg_attr(windows, allow(dead_code))]
pub fn parse_proc_line(line: &str) -> Option<(SocketAddr, SocketAddr, u32, u64)> {
    let f: Vec<&str> = line.split_whitespace().collect();
    if f.len() < 10 || !f[0].ends_with(':') {
        return None;
    }
    Some((parse_proc_addr(f[1])?, parse_proc_addr(f[2])?, u32::from_str_radix(f[3], 16).ok()?, f[9].parse().ok()?))
}

/// Garde les communications des adresses de la carte, triées : établies d'abord, puis par
/// programme et port.
pub fn keep_for(mut all: Vec<Conn>, ips: &[IpAddr]) -> Vec<Conn> {
    all.retain(|c| ips.contains(&c.local.ip()));
    all.sort_by(|a, b| (a.state != "ESTABLISHED", &a.process, a.local.port()).cmp(&(b.state != "ESTABLISHED", &b.process, b.local.port())));
    all
}

/// Communications des adresses `ips` (celles de la carte).
pub fn list(ips: &[IpAddr]) -> Vec<Conn> {
    keep_for(system::all(), ips)
}

#[cfg(windows)]
mod system {
    use super::{win_port, win_tcp_state, Conn};
    use std::collections::HashMap;
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GetExtendedTcpTable, GetExtendedUdpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCPROW_OWNER_PID, MIB_UDP6ROW_OWNER_PID, MIB_UDPROW_OWNER_PID, TCP_TABLE_OWNER_PID_ALL, UDP_TABLE_OWNER_PID,
    };
    use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6};

    /// Table brute (nombre d'entrées puis lignes) dans un tampon aligné, agrandi à la
    /// demande du système. `udp` : table UDP au lieu de TCP.
    fn table(af: u16, udp: bool) -> Vec<u64> {
        let mut len = 0u32;
        let mut buf: Vec<u64> = Vec::new();
        for _ in 0..4 {
            // SAFETY : tampon de `len` octets au moins (ou nul pour demander la taille).
            let r = unsafe {
                let p = if buf.is_empty() { std::ptr::null_mut() } else { buf.as_mut_ptr().cast() };
                if udp {
                    GetExtendedUdpTable(p, &mut len, 0, u32::from(af), UDP_TABLE_OWNER_PID, 0)
                } else {
                    GetExtendedTcpTable(p, &mut len, 0, u32::from(af), TCP_TABLE_OWNER_PID_ALL, 0)
                }
            };
            match r {
                0 if !buf.is_empty() => return buf,
                // ERROR_INSUFFICIENT_BUFFER : la table a grandi, nouvelle taille donnée.
                122 | 0 => buf = vec![0u64; (len as usize).div_ceil(8) + 64],
                _ => return Vec::new(),
            }
        }
        Vec::new()
    }

    /// Lignes de type `T` d'une table (premier mot : nombre d'entrées, puis les lignes).
    fn rows<T: Copy>(buf: &[u64]) -> Vec<T> {
        if buf.is_empty() {
            return Vec::new();
        }
        // SAFETY : la table commence par un u32 (nombre d'entrées) suivi des lignes,
        // alignées sur 4 octets ; le nombre est borné par la taille du tampon.
        unsafe {
            let base = buf.as_ptr().cast::<u8>();
            let count = *base.cast::<u32>() as usize;
            let max = (buf.len() * 8).saturating_sub(4) / std::mem::size_of::<T>();
            let first = base.add(4).cast::<T>();
            (0..count.min(max)).map(|i| std::ptr::read_unaligned(first.add(i))).collect()
        }
    }

    /// Nom de l'exécutable de chaque processus (liste des processus du système).
    fn processes() -> HashMap<u32, String> {
        use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
        use windows_sys::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
        let mut out = HashMap::new();
        // SAFETY : instantané fermé à la fin ; structure initialisée avec sa taille.
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap == INVALID_HANDLE_VALUE {
                return out;
            }
            let mut e: PROCESSENTRY32W = std::mem::zeroed();
            e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            let mut ok = Process32FirstW(snap, &mut e) != 0;
            while ok {
                let n = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(e.szExeFile.len());
                out.insert(e.th32ProcessID, String::from_utf16_lossy(&e.szExeFile[..n]));
                ok = Process32NextW(snap, &mut e) != 0;
            }
            CloseHandle(snap);
        }
        out
    }

    pub fn all() -> Vec<Conn> {
        let names = processes();
        let name = |pid: u32| names.get(&pid).cloned().unwrap_or_else(|| if pid == 4 { "System".into() } else { format!("PID {pid}") });
        let v4 = |a: u32| IpAddr::V4(Ipv4Addr::from(a.to_ne_bytes()));
        let mut out = Vec::new();
        for r in rows::<MIB_TCPROW_OWNER_PID>(&table(AF_INET, false)) {
            let state = win_tcp_state(r.dwState);
            let remote = (state != "LISTEN").then(|| SocketAddr::new(v4(r.dwRemoteAddr), win_port(r.dwRemotePort)));
            out.push(Conn { proto: "TCP", local: SocketAddr::new(v4(r.dwLocalAddr), win_port(r.dwLocalPort)), remote, state, pid: r.dwOwningPid, process: name(r.dwOwningPid) });
        }
        for r in rows::<MIB_TCP6ROW_OWNER_PID>(&table(AF_INET6, false)) {
            let state = win_tcp_state(r.dwState);
            let remote = (state != "LISTEN").then(|| SocketAddr::new(IpAddr::V6(Ipv6Addr::from(r.ucRemoteAddr)), win_port(r.dwRemotePort)));
            out.push(Conn { proto: "TCP", local: SocketAddr::new(IpAddr::V6(Ipv6Addr::from(r.ucLocalAddr)), win_port(r.dwLocalPort)), remote, state, pid: r.dwOwningPid, process: name(r.dwOwningPid) });
        }
        for r in rows::<MIB_UDPROW_OWNER_PID>(&table(AF_INET, true)) {
            out.push(Conn { proto: "UDP", local: SocketAddr::new(v4(r.dwLocalAddr), win_port(r.dwLocalPort)), remote: None, state: "", pid: r.dwOwningPid, process: name(r.dwOwningPid) });
        }
        for r in rows::<MIB_UDP6ROW_OWNER_PID>(&table(AF_INET6, true)) {
            out.push(Conn { proto: "UDP", local: SocketAddr::new(IpAddr::V6(Ipv6Addr::from(r.ucLocalAddr)), win_port(r.dwLocalPort)), remote: None, state: "", pid: r.dwOwningPid, process: name(r.dwOwningPid) });
        }
        out
    }
}

#[cfg(not(windows))]
mod system {
    use super::{linux_tcp_state, parse_proc_line, Conn};
    use std::collections::HashMap;

    /// Inode de socket → (pid, nom du programme), par les descripteurs ouverts de chaque
    /// processus lisible.
    fn sockets() -> HashMap<u64, (u32, String)> {
        let mut out = HashMap::new();
        let Ok(dir) = std::fs::read_dir("/proc") else { return out };
        for p in dir.flatten() {
            let Ok(pid) = p.file_name().to_string_lossy().parse::<u32>() else { continue };
            let Ok(fds) = std::fs::read_dir(p.path().join("fd")) else { continue };
            let name = std::fs::read_to_string(p.path().join("comm")).map(|s| s.trim().to_owned()).unwrap_or_default();
            for fd in fds.flatten() {
                let Ok(target) = std::fs::read_link(fd.path()) else { continue };
                let t = target.to_string_lossy();
                if let Some(inode) = t.strip_prefix("socket:[").and_then(|r| r.strip_suffix(']')).and_then(|n| n.parse().ok()) {
                    out.insert(inode, (pid, name.clone()));
                }
            }
        }
        out
    }

    pub fn all() -> Vec<Conn> {
        let owners = sockets();
        let mut out = Vec::new();
        for (file, proto, tcp) in [("tcp", "TCP", true), ("tcp6", "TCP", true), ("udp", "UDP", false), ("udp6", "UDP", false)] {
            let Ok(text) = std::fs::read_to_string(format!("/proc/net/{file}")) else { continue };
            for line in text.lines().skip(1) {
                let Some((local, remote, st, inode)) = parse_proc_line(line) else { continue };
                let state = if tcp { linux_tcp_state(st) } else { "" };
                let (pid, process) = owners.get(&inode).cloned().unwrap_or((0, String::from("?")));
                let remote = (tcp && state != "LISTEN").then_some(remote);
                out.push(Conn { proto, local, remote, state, pid, process });
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_ports_are_in_network_order() {
        // Port 443 (0x01BB) stocké 0xBB01 dans le mot.
        assert_eq!(win_port(0xBB01), 443);
        assert_eq!(win_tcp_state(5), "ESTABLISHED");
    }

    #[test]
    fn parses_proc_net_lines() {
        let line = "   1: 0100007F:0035 00000000:0000 0A 00000000:00000000 00:00000000 00000000   101        0 12345 1 0000000000000000 100 0 0 10 0";
        let (l, r, st, inode) = parse_proc_line(line).unwrap();
        assert_eq!(l, "127.0.0.1:53".parse().unwrap());
        assert_eq!(r.port(), 0);
        assert_eq!(linux_tcp_state(st), "LISTEN");
        assert_eq!(inode, 12345);
        // IPv6 ::1 : trois mots nuls puis 01000000 (petit-boutiste).
        let v6 = parse_proc_addr("00000000000000000000000001000000:01BB").unwrap();
        assert_eq!(v6, "[::1]:443".parse().unwrap());
        assert!(parse_proc_line("  sl  local_address rem_address").is_none());
    }

    #[test]
    fn keeps_only_the_card_addresses_established_first() {
        let c = |ip: &str, port: u16, state: &'static str, p: &str| Conn { proto: "TCP", local: SocketAddr::new(ip.parse().unwrap(), port), remote: None, state, pid: 1, process: p.into() };
        let all = vec![c("10.0.0.5", 80, "LISTEN", "srv"), c("192.168.1.2", 5000, "ESTABLISHED", "b"), c("10.0.0.5", 51000, "ESTABLISHED", "a"), c("0.0.0.0", 135, "LISTEN", "x")];
        let kept = keep_for(all, &["10.0.0.5".parse().unwrap()]);
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[0].process, "a", "établies d'abord");
    }

    /// Machine réelle : au moins une communication lue sur le système (sans rien afficher).
    #[test]
    fn real_system_has_connections() {
        assert!(!system::all().is_empty());
    }
}
