//! Hilos que sacan el texto de lo que está pendiente.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::Ordering;

use anyhow::{Result, anyhow};

use super::{Shared, lock};
use crate::extract::{self, Outcome, pdf};
use crate::kind::{Reader, classify};
use crate::ocr;
use crate::store::{Job, State};
use crate::text::tidy;

/// Atiende la cola de `state` hasta que se pare el motor.
pub(super) fn run(shared: &Shared, state: State) {
    let is_ocr = state == State::PendingOcr;
    while !shared.stopping() {
        // Se mira el contador antes que la cola: un aviso que llegue entre
        // medias no se pierde.
        let seen = shared.wake_count();
        let resting =
            is_ocr && (shared.paused.load(Ordering::Relaxed) || !shared.config().ocr);
        let job = if resting { None } else { claim(shared, state) };
        let Some(job) = job else {
            shared.sleep_until_woken(seen);
            continue;
        };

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
            Ok(Some((next, body))) => {
                let saved = shared.store.finish(job.id, next, body.as_deref());
                if next == State::PendingOcr {
                    shared.wake_workers();
                }
                saved
            }
            Ok(None) => Ok(()),
            Err(_) if !job.path.exists() => shared.store.delete(&[job.id]),
            Err(err) => {
                tracing::debug!("{}: {err:#}", job.path.display());
                shared.store.fail(job.id)
            }
        };
        if let Err(err) = saved {
            tracing::warn!("no se pudo guardar {}: {err:#}", job.path.display());
            // El disco lleno o similar: insistir sin pausa no ayuda.
            shared.sleep_until_woken(shared.wake_count());
        }

        lock(&shared.busy).retain(|id| *id != job.id);
        let mut live = shared.live();
        if live.current == name {
            live.current = None;
        }
        drop(live);
        shared.changed();
    }
}

fn claim(shared: &Shared, state: State) -> Option<Job> {
    // Con el cerrojo puesto durante toda la consulta, dos hilos no pueden
    // elegir el mismo archivo.
    let mut busy = lock(&shared.busy);
    match shared.store.claim(state, &busy) {
        Ok(job) => job.inspect(|j| busy.push(j.id)),
        Err(err) => {
            tracing::warn!("no se pudo leer la cola: {err:#}");
            None
        }
    }
}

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

fn read_ocr(shared: &Shared, job: &Job) -> Result<Done> {
    let config = shared.config();
    if classify(&job.ext).1 == Reader::Pdf {
        let body = shared.store.body(job.id)?;
        let mut pages: Vec<String> = body.split('\u{c}').map(str::to_owned).collect();
        let scanned: Vec<usize> =
            pdf::pages_without_text(&body).take(ocr::MAX_PDF_PAGES).collect();
        let mut last_error = None;
        let mut read = 0;
        for page in &scanned {
            if shared.stopping() {
                return Ok(None);
            }
            let text = pdf::render(&shared.helper, &job.path, *page, ocr::PDF_PAGE_WIDTH)
                .and_then(|image| recognize(shared, image));
            match text {
                Ok(text) => {
                    read += 1;
                    if !text.is_empty() {
                        pages[*page] = text;
                    }
                }
                Err(err) => last_error = Some(err),
            }
        }
        // Que falle una página suelta no invalida las demás.
        return match last_error {
            Some(err) if read == 0 => Err(err),
            _ => Ok(Some((State::Ocr, Some(pages.join("\u{c}"))))),
        };
    }

    if job.size > config.max_ocr_bytes() {
        return Ok(Some((State::NameOnly, Some(String::new()))));
    }
    let text = recognize(shared, ocr::open_image(&job.path)?)?;
    Ok(Some((State::Ocr, Some(text))))
}

fn recognize(shared: &Shared, image: image::DynamicImage) -> Result<String> {
    match ocr::prepare(image) {
        Some(gray) => Ok(clean(&shared.engine.recognize(&gray)?)),
        None => Ok(String::new()),
    }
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
    fn ocr_noise_is_dropped() {
        assert_eq!(super::clean("TOTAL 34,40 €\n|\n~ — _ a\n\nGracias"), "TOTAL 34,40 €\n\nGracias");
    }
}
