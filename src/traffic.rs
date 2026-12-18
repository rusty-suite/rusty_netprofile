//! Trafic en direct de chaque carte : débit reçu / émis, calculé toutes les secondes à
//! partir des compteurs d'octets du système, avec l'historique des 5 dernières minutes (la
//! mini-courbe des cartes en montre la dernière minute, la vue détaillée tout).
//!
//! Les compteurs sont lus sans lancer de processus : `GetIfEntry2` (API native, via
//! `windows-sys`) sous Windows, `/sys/class/net/<if>/statistics/` sous Linux. La lecture se
//! fait dans un fil d'arrière-plan (`Monitor`) qui s'arrête de lui-même quand l'application
//! se ferme et se met en pause quand la fenêtre est réduite : l'interface ne fait que lire
//! les résultats.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

/// Nombre d'échantillons gardés (un par seconde) : 5 minutes.
pub const HISTORY_LEN: usize = 300;
/// Échantillons montrés par la mini-courbe des cartes (la dernière minute).
pub const SPARK_LEN: usize = 60;
/// Période d'échantillonnage.
const PERIOD: Duration = Duration::from_secs(1);
/// Débit au-delà duquel un recul de compteur est considéré comme une remise à zéro et non
/// comme un bouclage 32 bits (1,25 Go/s = 10 Gbit/s : au-delà d'une carte courante).
const MAX_PLAUSIBLE_RATE: f64 = 1.25e9;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Counters {
    pub rx: u64,
    pub tx: u64,
}

/// Octets par seconde entre deux lectures d'un compteur.
///
/// Compteur qui recule : soit bouclage d'un compteur 32 bits (la valeur précédente tenait
/// sur 32 bits et le delta reconstitué reste plausible), soit remise à zéro (carte
/// réinitialisée, redémarrage du pilote) : dans ce cas l'échantillon vaut 0 plutôt qu'un
/// pic absurde.
pub fn compute_rate(prev: u64, cur: u64, dt_secs: f64) -> f64 {
    if dt_secs <= 0.0 {
        return 0.0;
    }
    let delta = if cur >= prev {
        cur - prev
    } else if prev <= u64::from(u32::MAX) {
        (u64::from(u32::MAX) - prev) + cur + 1
    } else {
        return 0.0;
    };
    let rate = delta as f64 / dt_secs;
    if cur < prev && rate > MAX_PLAUSIBLE_RATE { 0.0 } else { rate }
}

/// Débit en unités lisibles (1024) : « 532 B/s », « 1.5 KB/s », « 12.3 MB/s ».
pub fn human_rate(bytes_per_sec: f64) -> String {
    const UNITS: [&str; 4] = ["B/s", "KB/s", "MB/s", "GB/s"];
    let mut v = bytes_per_sec.max(0.0);
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 { format!("{:.0} {}", v, UNITS[i]) } else { format!("{:.1} {}", v, UNITS[i]) }
}

/// Historique des débits d'une carte.
#[derive(Clone, Debug, Default)]
pub struct Series {
    pub rx: VecDeque<f64>,
    pub tx: VecDeque<f64>,
    /// Octets reçus et émis depuis le début de la mesure (ouverture du programme).
    pub total_rx: f64,
    pub total_tx: f64,
    last: Option<(Counters, Instant)>,
}

impl Series {
    /// Ajoute une lecture faite à l'instant `at`. La première lecture ne donne pas de débit.
    pub fn push(&mut self, c: Counters, at: Instant) {
        if let Some((prev, t0)) = self.last {
            let dt = at.saturating_duration_since(t0).as_secs_f64();
            let (rx, tx) = (compute_rate(prev.rx, c.rx, dt), compute_rate(prev.tx, c.tx, dt));
            self.total_rx += rx * dt;
            self.total_tx += tx * dt;
            push_capped(&mut self.rx, rx);
            push_capped(&mut self.tx, tx);
        }
        self.last = Some((c, at));
    }

    /// Oublie la dernière lecture (reprise après une pause : le premier delta couvrirait
    /// toute la pause et fausserait le débit).
    pub fn pause(&mut self) {
        self.last = None;
    }

    pub fn rx_now(&self) -> f64 {
        self.rx.back().copied().unwrap_or(0.0)
    }

    pub fn tx_now(&self) -> f64 {
        self.tx.back().copied().unwrap_or(0.0)
    }
}

fn push_capped(q: &mut VecDeque<f64>, v: f64) {
    if q.len() >= HISTORY_LEN {
        q.pop_front();
    }
    q.push_back(v);
}

/// Carte à surveiller : identifiant d'affichage + ce qu'il faut pour lire ses compteurs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub id: String,
    /// Index d'interface du système (Windows).
    pub index: u32,
    /// Nom d'interface du noyau (Linux).
    pub name: String,
}

/// Texte d'un compteur `/sys/class/net/<if>/statistics/*`.
#[cfg_attr(windows, allow(dead_code))]
pub fn parse_counter(text: &str) -> Option<u64> {
    text.trim().parse().ok()
}

#[cfg(windows)]
fn read_counters(t: &Target) -> Option<Counters> {
    use windows_sys::Win32::NetworkManagement::IpHelper::{GetIfEntry2, MIB_IF_ROW2};
    // SAFETY : structure de données brutes remplie par le système ; seul l'index est lu en entrée.
    let mut row: MIB_IF_ROW2 = unsafe { std::mem::zeroed() };
    row.InterfaceIndex = t.index;
    let status = unsafe { GetIfEntry2(&mut row) };
    (status == 0).then_some(Counters { rx: row.InOctets, tx: row.OutOctets })
}

#[cfg(not(windows))]
fn read_counters(t: &Target) -> Option<Counters> {
    let read = |file: &str| std::fs::read_to_string(format!("/sys/class/net/{}/statistics/{file}", t.name)).ok().and_then(|s| parse_counter(&s));
    Some(Counters { rx: read("rx_bytes")?, tx: read("tx_bytes")? })
}

#[derive(Default)]
struct Shared {
    targets: Vec<Target>,
    series: HashMap<String, Series>,
}

/// Surveillance du trafic. Le fil d'arrière-plan se termine quand le `Monitor` est détruit.
pub struct Monitor {
    shared: Arc<Mutex<Shared>>,
    active: Arc<AtomicBool>,
}

impl Monitor {
    pub fn start() -> Self {
        let shared = Arc::new(Mutex::new(Shared::default()));
        let active = Arc::new(AtomicBool::new(true));
        let (weak, flag) = (Arc::downgrade(&shared), active.clone());
        std::thread::spawn(move || run(weak, flag));
        Self { shared, active }
    }

    /// Définit les cartes à suivre (appelé à chaque relecture des cartes). Les historiques
    /// des cartes qui ne sont plus suivies sont supprimés.
    pub fn set_targets(&self, targets: Vec<Target>) {
        let Ok(mut s) = self.shared.lock() else { return };
        if s.targets == targets {
            return;
        }
        s.series.retain(|id, _| targets.iter().any(|t| &t.id == id));
        s.targets = targets;
    }

    /// Met la lecture en pause (fenêtre réduite) ou la reprend.
    pub fn set_active(&self, active: bool) {
        self.active.store(active, Ordering::Relaxed);
    }

    /// Lit l'historique d'une carte.
    pub fn with<R>(&self, id: &str, f: impl FnOnce(&Series) -> R) -> Option<R> {
        let s = self.shared.lock().ok()?;
        s.series.get(id).map(f)
    }
}

/// Boucle du fil : une lecture par seconde, arrêt quand le `Monitor` n'existe plus.
fn run(shared: Weak<Mutex<Shared>>, active: Arc<AtomicBool>) {
    loop {
        std::thread::sleep(PERIOD);
        let Some(shared) = shared.upgrade() else { return };
        let Ok(mut s) = shared.lock() else { return };
        let Shared { targets, series } = &mut *s;
        if !active.load(Ordering::Relaxed) {
            series.values_mut().for_each(Series::pause);
            continue;
        }
        let now = Instant::now();
        for t in targets.iter() {
            if let Some(c) = read_counters(t) {
                series.entry(t.id.clone()).or_default().push(c, now);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_from_counter_delta() {
        assert_eq!(compute_rate(1_000, 3_000, 2.0), 1_000.0);
        assert_eq!(compute_rate(500, 500, 1.0), 0.0);
        assert_eq!(compute_rate(0, 100, 0.0), 0.0);
    }

    #[test]
    fn rate_handles_32_bit_wrap() {
        // 4 294 967 000 -> 1 000 sur 1 s : (2^32 - 1 - prev) + cur + 1 = 1 296 octets.
        assert_eq!(compute_rate(4_294_967_000, 1_000, 1.0), 1_296.0);
    }

    #[test]
    fn rate_treats_reset_as_zero() {
        // Compteur 64 bits qui retombe à une petite valeur : remise à zéro, pas de pic.
        assert_eq!(compute_rate(10_000_000_000, 500, 1.0), 0.0);
        // Petite valeur qui recule : un bouclage donnerait ~4 Go/s, donc remise à zéro.
        assert_eq!(compute_rate(10, 5, 1.0), 0.0);
        assert_eq!(compute_rate(2_000_000_000, 10, 1.0), 0.0);
    }

    #[test]
    fn human_units() {
        assert_eq!(human_rate(0.0), "0 B/s");
        assert_eq!(human_rate(532.0), "532 B/s");
        assert_eq!(human_rate(1536.0), "1.5 KB/s");
        assert_eq!(human_rate(12.0 * 1024.0 * 1024.0), "12.0 MB/s");
        assert_eq!(human_rate(3.0 * 1024.0 * 1024.0 * 1024.0 * 1024.0), "3072.0 GB/s");
    }

    #[test]
    fn series_is_capped_and_skips_first_sample() {
        let mut s = Series::default();
        let t0 = Instant::now();
        s.push(Counters { rx: 0, tx: 0 }, t0);
        assert!(s.rx.is_empty());
        for i in 1..=(HISTORY_LEN as u64 + 10) {
            s.push(Counters { rx: i * 100, tx: i * 10 }, t0 + Duration::from_secs(i));
        }
        assert_eq!(s.rx.len(), HISTORY_LEN);
        assert_eq!(s.rx_now(), 100.0);
        assert_eq!(s.tx_now(), 10.0);
    }

    #[test]
    fn pause_drops_the_reference_reading() {
        let mut s = Series::default();
        let t0 = Instant::now();
        s.push(Counters { rx: 0, tx: 0 }, t0);
        s.pause();
        s.push(Counters { rx: 1_000_000, tx: 0 }, t0 + Duration::from_secs(60));
        assert!(s.rx.is_empty());
    }

    #[test]
    fn parses_sysfs_counter() {
        assert_eq!(parse_counter("123456\n"), Some(123_456));
        assert_eq!(parse_counter("n/a"), None);
    }

    /// Lecture réelle (système) : `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn reads_real_counters() {
        let i = netdev::get_default_interface().expect("carte par défaut");
        let t = Target { id: i.name.clone(), index: i.index, name: i.name };
        assert!(read_counters(&t).is_some());
    }
}
