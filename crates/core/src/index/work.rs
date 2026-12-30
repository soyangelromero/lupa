//! Hilos que sacan el texto de lo que está pendiente.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};

use super::{Shared, lock};
use crate::extract::{self, Outcome, pdf};
use crate::kind::{Reader, classify};
use crate::ocr;
use crate::store::{Finished, Job, State};
use crate::text::tidy;

/// Lo leído que aún no se ha guardado. Guardar de uno en uno obliga a SQLite a
/// reescribir las mismas páginas una y otra vez.
#[derive(Default)]
struct Batch {
    done: Vec<Finished>,
    bytes: usize,
    since: Option<Instant>,
}

impl Batch {
    fn push(&mut self, done: Finished) {
        self.bytes += done.body.as_ref().map_or(0, String::len);
        self.since.get_or_insert_with(Instant::now);
        self.done.push(done);
    }

    fn is_due(&self) -> bool {
        self.done.len() >= 32
            || self.bytes >= 4 * 1024 * 1024
            || self.since.is_some_and(|since| since.elapsed() >= Duration::from_secs(2))
    }

    fn save(&mut self, shared: &Shared) {
        let batch = std::mem::take(self).done;
        if batch.is_empty() {
            return;
        }
        let saved = shared.store.finish_all(&batch);
        // Si no se guardaron vuelven a la cola, sin contarlo como intento suyo.
        let failed = saved.is_err();
        if let Err(err) = saved {
            tracing::warn!("no se pudo guardar lo leído: {err:#}");
            let keys: Vec<_> = batch.iter().map(|d| d.key).collect();
            let _ = shared.store.release(&keys);
        }
        lock(&shared.busy).retain(|key| !batch.iter().any(|d| d.key == *key));
        shared.changed();
        if failed {
            // El disco lleno o similar: insistir sin pausa no ayuda.
            shared.sleep_until_woken(shared.wake_count());
        } else if batch.iter().any(|d| d.state == State::PendingOcr) {
            shared.wake_workers();
        }
    }
}

/// Atiende la cola de `state` hasta que se pare el motor.
pub(super) fn run(shared: &Shared, state: State) {
    let is_ocr = state == State::PendingOcr;
    let mut batch = Batch::default();
    let mut worked = Duration::ZERO;
    while !shared.stopping() {
        // Se mira el contador antes que la cola: un aviso que llegue entre
        // medias no se pierde.
        let seen = shared.wake_count();
        if is_ocr && shared.probe.load(Ordering::Acquire) {
            detect(shared);
        }
        let resting = is_ocr && !(active(shared) && is_my_turn(shared));
        let job = if resting { None } else { claim(shared, state) };
        let Some(job) = job else {
            batch.save(shared);
            if !is_ocr && !shared.pace.text_done.swap(true, Ordering::AcqRel) {
                shared.wake_workers();
            }
            shared.sleep_until_woken(seen);
            continue;
        };
        if !is_ocr {
            shared.pace.text_done.store(false, Ordering::Release);
        }

        let started = Instant::now();
        let name = job.path.file_name().map(|n| n.to_string_lossy().into_owned());
        shared.live().current = name.clone();
        shared.changed();

        let outcome = catch_unwind(AssertUnwindSafe(|| {
            if is_ocr { read_ocr(shared, &job) } else { read_text(shared, &job) }
        }))
        .unwrap_or_else(|_| Err(anyhow!("el lector falló de forma inesperada")));

        if shared.stopping() {
            return;
        }
        let saved = match outcome {
            Ok(Some((state, body))) => {
                // Sigue ocupado hasta que se guarda.
                batch.push(Finished { key: job.key, state, body });
                None
            }
            Ok(None) => Some(shared.store.release(&[job.key])),
            Err(_) if matches!(job.path.try_exists(), Ok(false)) => {
                Some(shared.store.discard(&job))
            }
            Err(err) => {
                tracing::debug!("{}: {err:#}", job.path.display());
                Some(shared.store.fail(job.key))
            }
        };
        if let Some(saved) = saved {
            if let Err(err) = saved {
                tracing::warn!("no se pudo guardar {}: {err:#}", job.path.display());
                shared.sleep_until_woken(shared.wake_count());
            }
            lock(&shared.busy).retain(|key| *key != job.key);
            shared.changed();
        }
        // Cada imagen cuesta segundos: esa se guarda ya.
        if is_ocr || batch.is_due() {
            batch.save(shared);
        }

        let mut live = shared.live();
        if live.current == name {
            live.current = None;
        }
        drop(live);
        worked += started.elapsed();
        rest(shared, &mut worked);
    }
}

fn rest(shared: &Shared, worked: &mut Duration) {
    if let Some(time) = shared.pace.rest(worked) {
        shared.rest(time);
    }
}

/// El OCR va detrás del texto, que cuesta mucho menos y sirve para más.
fn is_my_turn(shared: &Shared) -> bool {
    !shared.pace.gentle
        || shared.pace.text_done()
            && match shared.store.has_pending(State::PendingOcr) {
                Ok(true) => wait_for_calm(shared),
                _ => true,
            }
}

/// Espera a que los demás programas dejen sitio. `false` si mientras tanto el
/// OCR se apagó o hay texto que leer.
fn wait_for_calm(shared: &Shared) -> bool {
    if !shared.pace.gentle {
        return true;
    }
    let mut waiting = false;
    let calm = loop {
        if !active(shared) || !shared.pace.text_done() {
            break false;
        }
        match shared.pace.busy() {
            Some(false) => break true,
            None => shared.rest(Duration::from_secs(1)),
            Some(true) => {
                if !waiting {
                    waiting = true;
                    shared.live().ocr_waiting = true;
                    shared.changed();
                }
                shared.rest(Duration::from_secs(4));
            }
        }
    };
    if waiting {
        shared.live().ocr_waiting = false;
        shared.changed();
    }
    calm
}

fn claim(shared: &Shared, state: State) -> Option<Job> {
    // Con el cerrojo puesto durante toda la consulta, dos hilos no pueden
    // elegir el mismo archivo.
    let mut busy = lock(&shared.busy);
    match shared.store.claim(state, &busy) {
        Ok(job) => job.inspect(|j| busy.push(j.key)),
        Err(err) => {
            tracing::warn!("no se pudo leer la cola: {err:#}");
            None
        }
    }
}

/// `None` si se dejó a medias: el trabajo vuelve a la cola, si aún existe.
type Done = Option<(State, Option<String>)>;

fn read_text(shared: &Shared, job: &Job) -> Result<Done> {
    let config = shared.config();
    let (_, reader) = classify(&job.ext);
    let outcome = if reader == Reader::Pdf {
        if job.size > config.max_text_bytes() {
            Outcome::NameOnly
        } else {
            pdf::extract(&shared.helper, &job.path)?
        }
    } else {
        extract::extract(&job.path, &job.ext, reader, config.max_text_bytes())?
    };
    Ok(Some(match outcome {
        Outcome::Text(text) => (State::Text, Some(text)),
        // Lo legible ya se puede buscar mientras el OCR lee el resto.
        Outcome::NeedsOcr(text) => (State::PendingOcr, Some(text)),
        Outcome::NameOnly => (State::NameOnly, Some(String::new())),
    }))
}

fn detect(shared: &Shared) {
    let _guard = lock(&shared.probing);
    if shared.probe.swap(false, Ordering::AcqRel) {
        let availability = shared.engine.probe();
        shared.live().ocr = availability;
        shared.changed();
        shared.wake_workers();
    }
}

fn active(shared: &Shared) -> bool {
    !shared.stopping()
        && !shared.paused.load(Ordering::Relaxed)
        && shared.config().ocr
        && shared.live().ocr.ready
}

fn read_ocr(shared: &Shared, job: &Job) -> Result<Done> {
    if classify(&job.ext).1 == Reader::Pdf {
        let mut body = shared.store.body(job.key.id)?;
        let pages = shared.store.pending_pages(job.key, &body)?;
        if pages.is_empty() {
            return Ok(Some((State::Ocr, None)));
        }
        let mut worked = Duration::ZERO;
        for page in pages {
            rest(shared, &mut worked);
            if !wait_for_calm(shared) || !active(shared) || !shared.store.is_current(job)? {
                return Ok(None);
            }
            if page >= body.split('\x0c').count() {
                break;
            }
            let started = Instant::now();
            let updated = match read_page(shared, job, page) {
                Ok(text) => {
                    if !text.is_empty() {
                        body = merge(&body, page, &text);
                    }
                    Some(body.as_str())
                }
                Err(_) if !active(shared) => return Ok(None),
                Err(err) => {
                    tracing::debug!("Página {}: {err:#}", page + 1);
                    None
                }
            };
            if !shared.store.save_page(job.key, page, updated)? {
                break;
            }
            worked += started.elapsed();
            shared.changed();
        }
        return Ok(None);
    }
    if job.size > shared.config().max_ocr_bytes() {
        return Ok(Some((State::NameOnly, Some(String::new()))));
    }
    let Some((gray, ink)) = ocr::prepare_for(ocr::open_image(&job.path)?, false) else {
        return Ok(Some((State::Ocr, Some(String::new()))));
    };
    match recognize(shared, &gray, ink > 0) {
        Ok(text) => Ok(Some((State::Ocr, Some(text)))),
        Err(_) if !active(shared) => Ok(None),
        Err(e) => Err(e),
    }
}

fn merge(body: &str, page: usize, text: &str) -> String {
    let mut parts: Vec<_> = body.split('\x0c').collect();
    parts[page] = text;
    crate::text::truncate_chars(parts.join("\x0c"), extract::MAX_CHARS)
}

fn read_page(shared: &Shared, job: &Job, page: usize) -> Result<String> {
    let render =
        |dpi| pdf::render(&shared.helper, &job.path, page, dpi).map(|i| ocr::prepare_for(i, true));
    let Some((mut gray, ink)) = render(200)? else { return Ok(String::new()) };
    if (4..=8).contains(&ink)
        && gray.width().max(gray.height()) < 3600
        && gray.len() < 9_000_000
        && active(shared)
        && let Ok(Some((larger, _))) = render(300)
    {
        gray = larger;
    }
    recognize(shared, &gray, false)
}

fn recognize(shared: &Shared, gray: &image::GrayImage, rotate: bool) -> Result<String> {
    let raw = shared.engine.read(gray, rotate, &|| active(shared)).inspect_err(|_| {
        shared.probe.store(true, Ordering::Release);
        detect(shared);
    })?;
    Ok(crate::text::truncate_chars(clean(&raw.replace('\x0c', " ")), extract::MAX_CHARS))
}

/// En fotos sin texto los motores «ven» rayas y símbolos sueltos.
fn clean(raw: &str) -> String {
    let lines: Vec<&str> = raw
        .lines()
        .filter(|line| {
            let useful = line.chars().filter(|c| c.is_alphanumeric()).count();
            let total = line.chars().filter(|c| !c.is_whitespace()).count();
            total == 0 || (useful >= 2 && useful * 5 >= total * 2)
        })
        .collect();
    tidy(&lines.join("\n"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn unicode_page_limit() {
        let prefix = "ñ".repeat(crate::extract::MAX_CHARS - 2);
        assert_eq!(
            super::merge(&format!("{prefix}\x0c\x0cfin"), 1, "🌞á"),
            format!("{prefix}\x0c🌞")
        );
    }
    #[test]
    fn ocr_noise_is_dropped() {
        assert_eq!(
            super::clean("TOTAL 34,40 €\n|\n~ — _ a\n\nGracias"),
            "TOTAL 34,40 €\n\nGracias"
        );
    }
}
