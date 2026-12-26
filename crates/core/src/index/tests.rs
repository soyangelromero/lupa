//! El motor completo contra carpetas de verdad.

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use image::GrayImage;

use super::*;
use crate::query::Query;
use crate::search::search;

/// Finge leer siempre lo mismo.
struct FakeOcr;

impl OcrEngine for FakeOcr {
    fn probe(&self) -> Availability {
        Availability { ready: true, languages: vec!["spa".into()] }
    }
    fn recognize(&self, _: &GrayImage) -> Result<String> {
        Ok("texto escaneado de prueba".into())
    }
}

struct Bench {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    engine: Engine,
}

fn start(prepare: impl FnOnce(&Path), tweak: impl FnOnce(&mut Config)) -> Bench {
    let tmp = tempfile::tempdir().unwrap();
    // En macOS y Windows la carpeta temporal puede ser un enlace.
    let root = dunce(tmp.path()).join("docs");
    fs::create_dir(&root).unwrap();
    prepare(&root);
    let mut config = Config { folders: vec![root.clone()], ..Config::default() };
    tweak(&mut config);
    let store = Store::open(&tmp.path().join("index.db")).unwrap();
    let engine = Engine::start(store, config, None, Arc::new(FakeOcr), || {}).unwrap();
    let bench = Bench { _tmp: tmp, root, engine };
    bench.until("la primera indexación", |b| {
        let s = b.engine.status();
        !s.scanning && s.counts.files > 0 && s.counts.pending_text == 0
    });
    bench
}

fn dunce(path: &Path) -> PathBuf {
    let full = path.canonicalize().unwrap();
    let text = full.to_string_lossy();
    PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text))
}

impl Bench {
    fn until(&self, what: &str, done: impl Fn(&Bench) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while !done(self) {
            assert!(Instant::now() < deadline, "no llegó a pasar: {what}");
            std::thread::sleep(Duration::from_millis(30));
        }
    }

    fn find(&self, raw: &str) -> Vec<String> {
        search(self.engine.store(), &Query::parse(raw), 50)
            .unwrap()
            .hits
            .into_iter()
            .map(|h| h.name)
            .collect()
    }
}

#[test]
fn indexes_text_and_respects_exclusions() {
    let bench = start(
        |root| {
            fs::write(root.join("carta.txt"), "querida abuela").unwrap();
            fs::create_dir_all(root.join("node_modules/x")).unwrap();
            fs::write(root.join("node_modules/x/leer.txt"), "abuela").unwrap();
            fs::create_dir(root.join(".oculta")).unwrap();
            fs::write(root.join(".oculta/a.txt"), "abuela").unwrap();
            fs::create_dir_all(root.join("repo/.git")).unwrap();
            fs::write(root.join("repo/.gitignore"), "privado.txt\n").unwrap();
            fs::write(root.join("repo/privado.txt"), "abuela").unwrap();
        },
        |_| {},
    );
    assert_eq!(bench.find("abuela"), ["carta.txt"]);
}

#[test]
fn follows_changes_on_disk() {
    let bench = start(|root| fs::write(root.join("a.txt"), "primero").unwrap(), |_| {});

    fs::write(bench.root.join("nuevo.txt"), "segundo").unwrap();
    bench.until("archivo nuevo", |b| b.find("segundo") == ["nuevo.txt"]);

    fs::write(bench.root.join("a.txt"), "texto cambiado del todo").unwrap();
    bench.until("archivo cambiado", |b| b.find("cambiado") == ["a.txt"]);
    assert!(bench.find("primero").is_empty());

    // Una carpeta que aparece ya llena, y luego algo más dentro de ella.
    fs::create_dir_all(bench.root.join("sub/honda")).unwrap();
    fs::write(bench.root.join("sub/honda/b.txt"), "tercero").unwrap();
    bench.until("carpeta nueva", |b| b.find("tercero") == ["b.txt"]);
    fs::write(bench.root.join("sub/honda/c.txt"), "cuarto").unwrap();
    bench.until("archivo en carpeta nueva", |b| b.find("cuarto") == ["c.txt"]);

    fs::remove_dir_all(bench.root.join("sub")).unwrap();
    bench.until("carpeta borrada", |b| b.find("tercero").is_empty() && b.find("cuarto").is_empty());
}

#[test]
fn renamed_folders_keep_working() {
    let bench = start(
        |root| {
            fs::create_dir(root.join("vieja")).unwrap();
            fs::write(root.join("vieja/a.txt"), "tesoro").unwrap();
        },
        |_| {},
    );
    let id = |b: &Bench| {
        search(b.engine.store(), &Query::parse("tesoro"), 5).unwrap().hits.first().map(|h| h.id)
    };
    let before = id(&bench);
    fs::rename(bench.root.join("vieja"), bench.root.join("nueva")).unwrap();
    bench.until("carpeta renombrada", |b| b.find("tesoro en:nueva") == ["a.txt"]);
    assert!(bench.find("en:vieja").is_empty());
    if cfg!(target_os = "linux") {
        assert_eq!(id(&bench), before, "se conserva la ficha, no se relee");
    }
    fs::write(bench.root.join("nueva/b.txt"), "diamante").unwrap();
    bench.until("la carpeta renombrada sigue vigilada", |b| b.find("diamante") == ["b.txt"]);
}

#[test]
fn reads_images_and_scanned_pages() {
    let bench = start(
        |root| {
            image::DynamicImage::new_rgb8(200, 100).save(root.join("foto.png")).unwrap();
            let pdf = crate::extract::pdf::tests::sample(&["Una pagina con letras de verdad", ""]);
            fs::write(root.join("mixto.pdf"), pdf).unwrap();
        },
        |_| {},
    );
    bench.until("OCR", |b| b.engine.status().counts.pending_ocr == 0);
    let mut found = bench.find("escaneado");
    found.sort();
    assert_eq!(found, ["foto.png", "mixto.pdf"]);
    assert_eq!(bench.find("letras escaneado"), ["mixto.pdf"], "conviven ambos textos");
}

#[test]
fn changing_folders_updates_the_index() {
    let bench = start(
        |root| {
            fs::create_dir(root.join("uno")).unwrap();
            fs::create_dir(root.join("dos")).unwrap();
            fs::write(root.join("uno/a.txt"), "alfa").unwrap();
            fs::write(root.join("dos/b.txt"), "beta").unwrap();
        },
        |_| {},
    );
    let folders = vec![bench.root.join("uno")];
    bench.engine.set_config(Config { folders, ..Config::default() });
    bench.until("carpeta retirada", |b| b.find("beta").is_empty());
    assert_eq!(bench.find("alfa"), ["a.txt"]);
}

#[test]
fn unreadable_documents_do_not_block_the_queue() {
    let bench = start(
        |root| {
            fs::write(root.join("roto.docx"), "no es un zip").unwrap();
            fs::write(root.join("sano.txt"), "correcto").unwrap();
        },
        |_| {},
    );
    assert_eq!(bench.engine.status().counts.failed, 1);
    assert_eq!(bench.find("correcto"), ["sano.txt"]);
    assert_eq!(bench.find("roto"), ["roto.docx"], "por el nombre se sigue encontrando");
}
