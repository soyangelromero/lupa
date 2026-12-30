//! El motor completo contra carpetas de verdad.

use std::fs;
use std::path::Path;
use std::sync::atomic::AtomicUsize;
use std::time::{Duration, Instant, SystemTime};

use image::GrayImage;

use super::*;
use crate::query::Query;
use crate::search::search;

/// Finge leer siempre lo mismo.
struct FakeOcr;

impl OcrEngine for FakeOcr {
    fn probe(&self) -> Availability {
        Availability { ready: true, problem: None, languages: vec!["spa".into()] }
    }
    fn recognize(&self, _: &GrayImage) -> Result<String> {
        Ok("texto escaneado de prueba".into())
    }
}

/// Cuenta las lecturas y no las termina hasta que se le deja.
#[derive(Default)]
struct SlowOcr {
    started: AtomicUsize,
    released: AtomicBool,
}

impl OcrEngine for SlowOcr {
    fn probe(&self) -> Availability {
        FakeOcr.probe()
    }
    fn recognize(&self, _: &GrayImage) -> Result<String> {
        self.started.fetch_add(1, Ordering::SeqCst);
        let deadline = Instant::now() + Duration::from_secs(20);
        while !self.released.load(Ordering::SeqCst) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok("lectura de la imagen retirada".into())
    }
}

struct Bench {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    engine: Engine,
}

fn start(prepare: impl FnOnce(&Path), tweak: impl FnOnce(&mut Config)) -> Bench {
    start_with(Arc::new(FakeOcr), prepare, tweak)
}

fn start_with(
    ocr: Arc<dyn OcrEngine>,
    prepare: impl FnOnce(&Path),
    tweak: impl FnOnce(&mut Config),
) -> Bench {
    let tmp = tempfile::tempdir().unwrap();
    // En macOS y Windows la carpeta temporal puede ser un enlace.
    let root = dunce(tmp.path()).join("docs");
    fs::create_dir(&root).unwrap();
    prepare(&root);
    let mut config = Config { folders: vec![root.clone()], ..Config::default() };
    tweak(&mut config);
    let store = Store::open(&tmp.path().join("index.db")).unwrap();
    let engine = Engine::start(store, config, None, ocr, || {}).unwrap();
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

    /// Da tiempo a que los avisos del disco lleguen y se atiendan.
    fn settle(&self) {
        std::thread::sleep(Duration::from_millis(1500));
    }

    fn rescan(&self) {
        // El segundo recorrido no empieza hasta que acaba el primero.
        for _ in 0..2 {
            self.engine.rescan();
            std::thread::sleep(Duration::from_millis(150));
            self.until("el recorrido", |b| !b.engine.status().scanning);
        }
    }
}

fn set_time(path: &Path, seconds: u64, millis: u64) {
    let time = SystemTime::UNIX_EPOCH + Duration::from_millis(seconds * 1000 + millis);
    fs::File::options().write(true).open(path).unwrap().set_modified(time).unwrap();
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

#[test]
fn a_late_ocr_does_not_touch_the_file_that_replaced_it() {
    let ocr = Arc::new(SlowOcr::default());
    let picture = |root: &Path| {
        image::DynamicImage::new_rgb8(200, 100).save(root.join("foto.png")).unwrap();
    };
    let bench = start_with(ocr.clone(), picture, |_| {});
    bench.until("OCR en marcha", |_| ocr.started.load(Ordering::SeqCst) == 1);

    fs::remove_file(bench.root.join("foto.png")).unwrap();
    bench.until("foto olvidada", |b| b.find("foto").is_empty());
    fs::write(bench.root.join("otro.txt"), "completamente diferente").unwrap();
    bench.until("archivo nuevo", |b| b.find("diferente") == ["otro.txt"]);
    ocr.released.store(true, Ordering::SeqCst);
    bench.until("OCR terminado", |b| lock(&b.engine.shared.busy).is_empty());
    assert!(bench.find("retirada").is_empty());
    assert_eq!(bench.find("diferente"), ["otro.txt"]);
}

#[test]
fn rebuilding_during_ocr_reads_again() {
    let ocr = Arc::new(SlowOcr::default());
    let picture = |root: &Path| {
        image::DynamicImage::new_rgb8(200, 100).save(root.join("foto.png")).unwrap();
    };
    let bench = start_with(ocr.clone(), picture, |_| {});
    bench.until("OCR en marcha", |_| ocr.started.load(Ordering::SeqCst) == 1);
    bench.engine.rebuild().unwrap();
    bench.until("ficha nueva", |b| b.engine.status().counts.pending_ocr == 1);
    ocr.released.store(true, Ordering::SeqCst);
    bench.until("OCR repetido", |b| b.find("retirada") == ["foto.png"]);
    assert_eq!(ocr.started.load(Ordering::SeqCst), 2, "la primera lectura no vale");
}

#[test]
fn the_index_of_0_2_0_is_not_read_again() {
    let tmp = tempfile::tempdir().unwrap();
    let root = dunce(tmp.path()).join("docs");
    fs::create_dir(&root).unwrap();
    let path = tmp.path().join("index.db");
    fs::write(&path, include_bytes!("../../testdata/index-v1.db")).unwrap();
    // Los mismos archivos, con la fecha que apuntó aquella versión.
    let store = Store::open(&path).unwrap();
    store
        .write(|tx| {
            let folder = crate::paths::to_text(&root);
            let inside = format!("{folder}{}", std::path::MAIN_SEPARATOR);
            for (column, from, to) in
                [("path", "/ejemplo/docs/", inside), ("dir", "/ejemplo/docs", folder)]
            {
                let sql = format!("UPDATE files SET {column} = replace({column}, ?1, ?2)");
                tx.execute(&sql, [from, &to])?;
            }
            Ok(())
        })
        .unwrap();
    for (name, size) in [("cuentas.txt", 26), ("papel.png", 6626), ("roto.docx", 13)] {
        fs::write(root.join(name), vec![b'x'; size]).unwrap();
        set_time(&root.join(name), 1_767_254_400, 700);
    }
    let config = Config { folders: vec![root.clone()], ..Config::default() };
    let ocr = Arc::new(SlowOcr::default());
    let engine = Engine::start(store, config, None, ocr.clone(), || {}).unwrap();
    let bench = Bench { _tmp: tmp, root, engine };
    bench.rescan();
    bench.settle();

    assert_eq!(ocr.started.load(Ordering::SeqCst), 0);
    assert_eq!(bench.find("presupuesto"), ["cuentas.txt"]);
    assert_eq!(bench.find("camion"), ["papel.png"]);
    let known = |b: &Bench| {
        let path = crate::paths::to_text(&b.root.join("cuentas.txt"));
        b.engine.store().known(&path).unwrap().unwrap()
    };
    assert_eq!(known(&bench).nanos, Some(700_000_000), "la fecha se completa al pasar");

    // Y a partir de ahí se distinguen cambios dentro del mismo segundo.
    fs::write(bench.root.join("cuentas.txt"), vec![b'y'; 26]).unwrap();
    set_time(&bench.root.join("cuentas.txt"), 1_767_254_400, 900);
    bench.rescan();
    bench.until("cambio visto", |b| b.find("presupuesto").is_empty());
}

#[test]
fn a_change_within_the_same_second_is_noticed() {
    let bench = start(
        |root| {
            fs::write(root.join("marca.txt"), "zafiro").unwrap();
            set_time(&root.join("marca.txt"), 1_767_254_400, 100);
        },
        |_| {},
    );
    let file = bench.root.join("marca.txt");
    fs::write(&file, "correo").unwrap();
    set_time(&file, 1_767_254_400, 800);
    bench.until("cambio con otra fracción", |b| b.find("correo") == ["marca.txt"]);
    assert!(bench.find("zafiro").is_empty());

    // Ni siquiera con la misma fecha exacta, si el sistema avisó de que se
    // escribió en él. Windows no lo distingue de un cambio de permisos.
    if cfg!(target_os = "linux") {
        fs::write(&file, "cobalt").unwrap();
        set_time(&file, 1_767_254_400, 800);
        bench.until("cambio con idéntica fecha", |b| b.find("cobalt") == ["marca.txt"]);

        // Guardar aparte y sustituir, como hacen muchos editores.
        let other = bench.root.join("marca.txt.nuevo");
        fs::write(&other, "marfil").unwrap();
        set_time(&other, 1_767_254_400, 800);
        fs::rename(&other, &file).unwrap();
        bench.until("archivo sustituido", |b| b.find("marfil") == ["marca.txt"]);
    }
}

#[test]
fn rules_apply_the_same_on_every_path() {
    let bench = start(
        |root| {
            fs::create_dir_all(root.join("repo/.git/info")).unwrap();
            fs::create_dir_all(root.join("repo/sub")).unwrap();
            fs::write(root.join("repo/.git/info/exclude"), "excluido.txt\n").unwrap();
            fs::write(root.join("repo/sub/.gitignore"), "/anidado.txt\n").unwrap();
            fs::write(root.join("repo/normal.txt"), "perla").unwrap();
        },
        |_| {},
    );
    let at = |path: &str| bench.root.join(path);
    let sorted = |b: &Bench| {
        let mut found = b.find("perla");
        found.sort();
        found
    };

    // Altas y traslados con Lupa abierta.
    fs::write(at("repo/excluido.txt"), "perla").unwrap();
    fs::write(at("repo/sub/anidado.txt"), "perla").unwrap();
    fs::write(at("repo/anidado.txt"), "perla").unwrap();
    fs::write(at("repo/movido.txt"), "perla").unwrap();
    bench.until("altas", |b| sorted(b) == ["anidado.txt", "movido.txt", "normal.txt"]);
    fs::rename(at("repo/movido.txt"), at("repo/sub/excluido.txt")).unwrap();
    bench.until("traslado a un nombre excluido", |b| sorted(b) == ["anidado.txt", "normal.txt"]);
    bench.settle();
    assert_eq!(sorted(&bench), ["anidado.txt", "normal.txt"]);
    bench.rescan();
    assert_eq!(sorted(&bench), ["anidado.txt", "normal.txt"], "un recorrido ve lo mismo");

    // Cambiar una regla vuelve a mirar lo que ya había.
    fs::write(at("repo/.gitignore"), "normal.txt\n").unwrap();
    bench.until("regla nueva", |b| sorted(b) == ["anidado.txt"]);
    fs::write(at("repo/.git/info/exclude"), "# nada\n").unwrap();
    bench.until("regla retirada", |b| sorted(b) == ["anidado.txt", "excluido.txt", "excluido.txt"]);
    fs::remove_file(at("repo/.gitignore")).unwrap();
    bench.until("sin .gitignore", |b| b.find("normal") == ["normal.txt"]);
    let live = sorted(&bench);
    bench.engine.rebuild().unwrap();
    bench.until("índice rehecho", |b| sorted(b) == live);
}

#[cfg(unix)]
#[test]
fn a_locked_folder_is_not_a_deleted_one() {
    use std::os::unix::fs::PermissionsExt;
    let bench = start(
        |root| {
            fs::create_dir_all(root.join("privada/honda")).unwrap();
            fs::write(root.join("privada/honda/guardado.txt"), "rubí").unwrap();
            fs::write(root.join("privado.txt"), "rubí").unwrap();
        },
        |_| {},
    );
    let folder = bench.root.join("privada");
    let lock = |mode| fs::set_permissions(&folder, fs::Permissions::from_mode(mode)).unwrap();
    lock(0o000);
    if fs::read_dir(&folder).is_ok() {
        return; // El administrador lo lee todo: aquí no hay nada que probar.
    }
    bench.until("aviso", |b| b.find("rubi").len() == 2);
    fs::remove_file(bench.root.join("privado.txt")).unwrap();
    bench.rescan();
    bench.settle();
    let found = bench.find("rubi");
    let unreadable = bench.engine.status().unreadable;
    lock(0o700);
    assert_eq!(found, ["guardado.txt"], "se olvida el borrado y se conserva el inaccesible");
    assert_eq!(unreadable, std::slice::from_ref(&folder));

    // Al recuperar el acceso se vuelve a mirar sin pedirlo.
    bench.until("acceso recuperado", |b| b.engine.status().unreadable.is_empty());
    fs::remove_file(folder.join("honda/guardado.txt")).unwrap();
    bench.until("borrado de verdad", |b| b.find("rubi").is_empty());
}

#[cfg(target_os = "linux")]
#[test]
fn names_that_are_not_text_keep_their_identity() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let odd = |bytes: &'static [u8]| Path::new(OsStr::from_bytes(bytes)).to_owned();
    let bench = start(
        |root| {
            fs::write(root.join(odd(b"ruta\xfe.txt")), "ámbar").unwrap();
            fs::write(root.join(odd(b"ruta\xff.txt")), "coral").unwrap();
            fs::write(root.join("ruta\u{fffd}.txt"), "jade").unwrap();
        },
        |_| {},
    );
    let path_of = |b: &Bench, raw: &str| {
        let mut hits = search(b.engine.store(), &Query::parse(raw), 5).unwrap().hits;
        assert!(hits.len() <= 1);
        hits.pop().map(|hit| hit.file())
    };
    assert_eq!(bench.find("nombre:ruta").len(), 3);
    assert_eq!(path_of(&bench, "ambar"), Some(bench.root.join(odd(b"ruta\xfe.txt"))));
    assert_eq!(path_of(&bench, "coral"), Some(bench.root.join(odd(b"ruta\xff.txt"))));
    assert_eq!(path_of(&bench, "jade"), Some(bench.root.join("ruta\u{fffd}.txt")));

    let (from, to) = (odd(b"ruta\xfe.txt"), odd(b"lugar\xfe.txt"));
    fs::rename(bench.root.join(from), bench.root.join(&to)).unwrap();
    bench.until("cambio de nombre", |b| path_of(b, "ambar") == Some(b.root.join(&to)));
    fs::remove_file(bench.root.join(odd(b"ruta\xff.txt"))).unwrap();
    bench.until("borrado", |b| path_of(b, "coral").is_none());
    assert!(path_of(&bench, "jade").is_some());
    bench.rescan();
    assert_eq!(bench.find("ext:txt").len(), 2);
}

#[test]
fn detect_without_restart() {
    #[derive(Default)]
    struct Installed(AtomicBool);
    impl OcrEngine for Installed {
        fn probe(&self) -> Availability {
            if self.0.load(Ordering::Relaxed) { FakeOcr.probe() } else { Availability::default() }
        }
        fn recognize(&self, _: &GrayImage) -> Result<String> {
            Ok("ñ".repeat(crate::extract::MAX_CHARS + 1))
        }
    }
    let ocr = Arc::new(Installed::default());
    let b = start_with(
        ocr.clone(),
        |root| GrayImage::new(120, 80).save(root.join("a.png")).unwrap(),
        |_| {},
    );
    assert_eq!(b.engine.status().counts.pending_ocr, 1);
    ocr.0.store(true, Ordering::Relaxed);
    b.engine.detect_ocr();
    b.until("imagen tras instalar", |b| b.engine.status().counts.readable == 1);
    let store = b.engine.store();
    let key = store.known(b.root.join("a.png").to_str().unwrap()).unwrap().unwrap().key;
    assert_eq!(store.body(key.id).unwrap().chars().count(), crate::extract::MAX_CHARS);
}

#[test]
fn retry_only_failed_pages() {
    #[derive(Default)]
    struct Pages(AtomicUsize);
    impl OcrEngine for Pages {
        fn probe(&self) -> Availability {
            FakeOcr.probe()
        }
        fn recognize(&self, _: &GrayImage) -> Result<String> {
            match self.0.fetch_add(1, Ordering::SeqCst) {
                0 => Ok("primera".into()),
                2 => Ok(String::new()),
                5 => Ok("segunda".into()),
                _ => anyhow::bail!("fallo de página"),
            }
        }
    }
    let ocr = Arc::new(Pages::default());
    let b = start_with(
        ocr.clone(),
        |root| {
            fs::write(root.join("a.pdf"), crate::extract::pdf::tests::sample(&["", "", ""]))
                .unwrap();
        },
        |_| {},
    );
    b.until("fallo parcial", |b| b.engine.status().counts.failed == 1);
    assert_eq!(b.engine.status().counts.failed_pages, 1);
    assert_eq!(ocr.0.load(Ordering::SeqCst), 5);
    b.engine.refresh();
    b.until("reintento", |b| b.engine.status().counts.readable == 1);
    assert_eq!(ocr.0.load(Ordering::SeqCst), 6);
    assert_eq!(b.find("primera segunda"), ["a.pdf"]);
}

#[test]
fn pause_between_pages() {
    let ocr = Arc::new(SlowOcr::default());
    let b = start_with(
        ocr.clone(),
        |root| {
            fs::write(root.join("tres.pdf"), crate::extract::pdf::tests::sample(&["", "", ""]))
                .unwrap();
        },
        |_| {},
    );
    b.until("primera página", |_| ocr.started.load(Ordering::SeqCst) == 1);
    b.engine.set_ocr_paused(true);
    ocr.released.store(true, Ordering::SeqCst);
    b.until("pausa", |b| b.engine.status().current.is_none() && !b.find("retirada").is_empty());
    assert_eq!(ocr.started.load(Ordering::SeqCst), 1);
    b.engine.set_ocr_paused(false);
    b.until("reanudar", |b| b.engine.status().counts.readable == 1);
    assert_eq!(ocr.started.load(Ordering::SeqCst), 3);
}
