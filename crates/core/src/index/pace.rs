//! A qué ritmo se lee.
//!
//! La prioridad baja no basta para que indexar no se note: calienta el equipo
//! igual y, en Linux, cuenta solo frente a lo que se abrió en la misma sesión.
//! Así que se descansa tanto como se trabaja, y el OCR, que es lo que más
//! cuesta, espera a que los demás programas estén tranquilos.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::lock;

/// Parte de toda la CPU que pueden usar los demás sin que se les deje solos.
const BUSY: f32 = 0.25;
/// Se trabaja a ratos de esto; descansar tras cada archivo pequeño saldría más
/// caro que leerlo.
const STRETCH: Duration = Duration::from_millis(200);
const LONGEST_REST: Duration = Duration::from_secs(4);
/// Con menos, lo medido es ruido.
const SHORTEST_SAMPLE: Duration = Duration::from_millis(200);
const FRESH: Duration = Duration::from_secs(15);

pub(super) struct Pace {
    /// `false` lee sin descansar y todo a la vez.
    pub gentle: bool,
    /// No queda texto por leer: le toca al OCR.
    pub text_done: AtomicBool,
    others: Mutex<Option<(Instant, f32)>>,
}

impl Pace {
    pub fn new(gentle: bool) -> Pace {
        Pace { gentle, text_done: AtomicBool::new(false), others: Mutex::new(None) }
    }

    pub fn text_done(&self) -> bool {
        self.text_done.load(Ordering::Acquire)
    }

    /// Lo que usan los demás programas, si se ha mirado hace poco.
    fn others(&self) -> Option<f32> {
        lock(&self.others).filter(|(at, _)| at.elapsed() < FRESH).map(|(_, share)| share)
    }

    /// `None` si hace falta mirarlo otra vez.
    pub fn busy(&self) -> Option<bool> {
        self.others().map(|share| share >= BUSY)
    }

    /// Duerme con `sleep` y mira cuánto trabajan mientras los demás. Como aquí
    /// se está parado, no hay que descontar nada propio.
    pub fn watch(&self, time: Duration, sleep: impl FnOnce(Duration)) {
        let before = (time >= SHORTEST_SAMPLE).then(cpu_times).flatten();
        sleep(time);
        if let (Some(before), Some(after)) = (before, cpu_times()) {
            let total = after.total.saturating_sub(before.total);
            if total > 0 {
                let used = after.used.saturating_sub(before.used);
                *lock(&self.others) = Some((Instant::now(), used as f32 / total as f32));
            }
        }
    }

    /// Cuánto descansar tras haber trabajado `worked`. Hasta que no se junta un
    /// rato, nada: `worked` se queda como está.
    pub fn rest(&self, worked: &mut Duration) -> Option<Duration> {
        if !self.gentle || *worked < STRETCH {
            return None;
        }
        let times = if self.busy() == Some(true) { 3 } else { 1 };
        Some((std::mem::take(worked) * times).min(LONGEST_REST))
    }
}

struct Times {
    used: u64,
    total: u64,
}

/// Lo hecho con prioridad baja no cuenta: ya cede el paso por sí mismo.
#[cfg(target_os = "linux")]
fn cpu_times() -> Option<Times> {
    parse(&std::fs::read_to_string("/proc/stat").ok()?)
}

#[cfg(target_os = "linux")]
fn parse(stat: &str) -> Option<Times> {
    let line = stat.lines().next()?.strip_prefix("cpu ")?;
    let times: Vec<u64> = line.split_whitespace().map_while(|n| n.parse().ok()).collect();
    // usuario, usuario con prioridad baja, sistema, parada, esperando al disco,
    // interrupciones, interrupciones aplazadas, robada por otra máquina
    let [user, _nice, system, _idle, _disk, irq, softirq, steal, ..] = times[..] else {
        return None;
    };
    Some(Times { used: user + system + irq + softirq + steal, total: times[..8].iter().sum() })
}

#[cfg(windows)]
fn cpu_times() -> Option<Times> {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::GetSystemTimes;
    let (mut idle, mut kernel, mut user) =
        (FILETIME::default(), FILETIME::default(), FILETIME::default());
    // SAFETY: las tres salidas viven lo que dura la llamada.
    unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.ok()?;
    let ticks = |t: FILETIME| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
    // El tiempo del núcleo incluye el de inactividad.
    let total = ticks(kernel) + ticks(user);
    Some(Times { used: total.saturating_sub(ticks(idle)), total })
}

#[cfg(not(any(target_os = "linux", windows)))]
fn cpu_times() -> Option<Times> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rests_as_long_as_it_worked() {
        let pace = Pace::new(true);
        let mut worked = Duration::from_millis(50);
        assert_eq!(pace.rest(&mut worked), None);
        assert_eq!(worked, Duration::from_millis(50), "se va juntando");

        worked = Duration::from_millis(600);
        assert_eq!(pace.rest(&mut worked), Some(Duration::from_millis(600)));
        assert_eq!(worked, Duration::ZERO);

        *lock(&pace.others) = Some((Instant::now(), 0.6));
        worked = Duration::from_millis(600);
        assert_eq!(pace.rest(&mut worked), Some(Duration::from_millis(1800)));
        worked = Duration::from_secs(60);
        assert_eq!(pace.rest(&mut worked), Some(LONGEST_REST));

        worked = Duration::from_secs(1);
        assert_eq!(Pace::new(false).rest(&mut worked), None);
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn low_priority_work_is_not_a_nuisance() {
        let times = parse("cpu  10 500 5 100 7 1 2 3 0 0\ncpu0 1 2 3").unwrap();
        assert_eq!((times.used, times.total), (21, 628));
        assert!(parse("otra cosa").is_none());
        assert!(cpu_times().is_some());
    }
}
