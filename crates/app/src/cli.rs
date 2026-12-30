//! Línea de comandos.

use std::ffi::OsString;
use std::io::{Cursor, IsTerminal, Write};
use std::path::Path;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use lupa_core::extract::pdf;
use lupa_core::search::Hit;
use lupa_core::text::Segment;
use lupa_core::{Query, Store, paths, search};

use crate::ipc::{self, Command, Unanswered};
use crate::ui;

const HELP: &str = "\
Lupa: busca tus archivos por nombre y por lo que tienen dentro.

Uso: lupa [orden]

  (sin orden)           abre la ventana
  toggle                abre la ventana, o la cierra si ya está abierta
  show [texto]          abre la ventana buscando ese texto
  hide                  cierra la ventana
  --background          arranca sin abrir la ventana
  quit                  cierra Lupa del todo

  search <texto>        busca desde la terminal
      --json            una línea JSON por resultado
      -n, --limit N     cuántos resultados (20)
      -0                solo rutas, separadas por NUL (para xargs -0)
  status                estado del índice
  rescan                vuelve a recorrer las carpetas
  licenses              licencias de Lupa y de lo que lleva dentro

  -h, --help            esta ayuda
  -V, --version         versión

Filtros: ext:pdf  tipo:imagen  en:Trabajo  nombre:informe  fecha:2026-03
         desde:2026  hasta:ayer  tamaño:>10mb  \"frase exacta\"  -excluir";

/// Van dentro del ejecutable: en Windows se reparte él solo.
const LICENSES: [&str; 3] = [
    include_str!("../../../NOTICE"),
    include_str!("../../../LICENSE"),
    include_str!("../assets/fonts/Inter-LICENSE.txt"),
];

/// Órdenes internas para lo que va en un proceso aparte.
pub fn helper(args: &[OsString]) -> Option<ExitCode> {
    let result = match args.first()?.to_str()? {
        #[cfg(windows)]
        "__ocr" => lupa_core::ocr::helper(&args[1..])
            .and_then(|s| Ok(std::io::stdout().write_all(s.as_bytes())?)),
        #[cfg(target_os = "linux")]
        crate::platform::CLIPBOARD_COMMAND => crate::platform::hold_clipboard(),
        pdf::EXTRACT_COMMAND => extract(args),
        pdf::RENDER_COMMAND => render(args),
        _ => return None,
    };
    Some(match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("{err:#}");
            ExitCode::FAILURE
        }
    })
}

fn extract(args: &[OsString]) -> Result<()> {
    let text = pdf::extract_here(Path::new(args.get(1).context("falta la ruta")?))?;
    Ok(std::io::stdout().write_all(text.as_bytes())?)
}

fn render(args: &[OsString]) -> Result<()> {
    let [_, path, page, dpi] = args else { bail!("argumentos incorrectos") };
    let number =
        |v: &OsString| v.to_str().and_then(|v| v.parse::<u32>().ok()).context("no es un número");
    let image = pdf::render_here(Path::new(path), number(page)? as usize, number(dpi)?)?;
    let mut png = Vec::new();
    image.write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)?;
    Ok(std::io::stdout().write_all(&png)?)
}

pub fn run(args: &[OsString]) -> Result<ExitCode> {
    let args: Vec<String> = args.iter().map(|a| a.to_string_lossy().into_owned()).collect();
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words[..] {
        [] => open(Command::Show(None), true),
        ["toggle"] => open(Command::Toggle, true),
        ["show"] => open(Command::Show(None), true),
        ["show", ref text @ ..] => open(Command::Show(Some(text.join(" "))), true),
        // Con una instancia ya en marcha no hay nada que hacer.
        ["--background"] => open(Command::Ping, false),
        ["hide"] => tell(Command::Hide),
        ["quit"] => tell(Command::Quit),
        ["rescan"] => tell(Command::Rescan),
        ["search", ref rest @ ..] => search_command(rest),
        ["status"] => status(),
        ["licenses"] => {
            println!("{}", LICENSES.map(str::trim).join(&format!("\n\n{}\n\n", "-".repeat(72))));
            Ok(ExitCode::SUCCESS)
        }
        ["-h" | "--help" | "help"] => {
            println!("{HELP}");
            Ok(ExitCode::SUCCESS)
        }
        ["-V" | "--version"] => {
            println!("lupa {}", env!("CARGO_PKG_VERSION"));
            Ok(ExitCode::SUCCESS)
        }
        _ => bail!("no entiendo «{}». Prueba con lupa --help", words.join(" ")),
    }
}

/// Entrega la orden a la instancia en marcha o, si no la hay, se convierte en
/// ella.
fn open(command: Command, visible: bool) -> Result<ExitCode> {
    let deadline = Instant::now() + Duration::from_secs(4);
    let instance = loop {
        match ipc::send(&command) {
            Ok(()) => return Ok(ExitCode::SUCCESS),
            Err(err @ Unanswered::Busy) => return Err(err.into()),
            Err(Unanswered::NotRunning) => {}
        }
        if let Some(instance) = ipc::claim()? {
            break instance;
        }
        // Otra está arrancando o terminando: enseguida contesta o deja el sitio.
        if Instant::now() > deadline {
            return Err(Unanswered::Busy.into());
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let text = match command {
        Command::Show(text) => text,
        _ => None,
    };
    ui::run(visible, text)?;
    drop(instance);
    Ok(ExitCode::SUCCESS)
}

fn tell(command: Command) -> Result<ExitCode> {
    ipc::send(&command)?;
    Ok(ExitCode::SUCCESS)
}

fn search_command(args: &[&str]) -> Result<ExitCode> {
    let (mut json, mut nul, mut limit) = (false, false, 20);
    let mut text: Vec<&str> = Vec::new();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match *arg {
            "--json" => json = true,
            "-0" => nul = true,
            "-n" | "--limit" => {
                limit =
                    args.next().and_then(|n| n.parse().ok()).context("-n necesita un número")?;
            }
            "--" => text.extend(args.by_ref()),
            word => text.push(word),
        }
    }
    let store = existing_index()?;
    let results = search::search(&store, &Query::parse(&text.join(" ")), limit)?;
    let mut out = std::io::stdout().lock();
    if let Some(fixed) = results.corrected.as_ref().filter(|_| !json && !nul) {
        eprintln!("Sin resultados exactos. Buscando «{fixed}».");
    }
    let color = std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none();
    for hit in &results.hits {
        if json {
            writeln!(out, "{}", to_json(hit))?;
        } else if nul {
            // Los bytes tal cual: un nombre no tiene por qué ser texto.
            out.write_all(hit.file().as_os_str().as_encoded_bytes())?;
            out.write_all(b"\0")?;
        } else {
            out.write_all(hit.file().as_os_str().as_encoded_bytes())?;
            out.write_all(b"\n")?;
            if !hit.snippet.is_empty() {
                writeln!(out, "    {}", paint(&hit.snippet, color))?;
            }
        }
    }
    // Como grep: sin resultados, código 1.
    Ok(if results.hits.is_empty() { ExitCode::FAILURE } else { ExitCode::SUCCESS })
}

/// JSON solo admite texto. Si la ruta no lo es, `path` vale para enseñarla y
/// `path_hex` lleva los bytes de verdad.
fn to_json(hit: &Hit) -> serde_json::Value {
    let file = hit.file();
    let mut line = serde_json::json!({
        "path": file.to_string_lossy(), "name": hit.name, "size": hit.size,
        "modified": hit.mtime,
        "snippet": hit.snippet.iter().map(|s| s.text.as_str()).collect::<String>(),
    });
    if file.to_str().is_none() {
        let bytes = file.as_os_str().as_encoded_bytes();
        line["path_hex"] = bytes.iter().map(|b| format!("{b:02x}")).collect::<String>().into();
    }
    line
}

fn paint(segments: &[Segment], color: bool) -> String {
    segments
        .iter()
        .map(|s| {
            // Un documento puede llevar secuencias que alteren la terminal.
            let text: String = s.text.chars().filter(|c| !c.is_control()).collect();
            if s.hit && color { format!("\x1b[1;33m{text}\x1b[0m") } else { text }
        })
        .collect()
}

fn status() -> Result<ExitCode> {
    let counts = existing_index()?.counts()?;
    let running = ipc::send(&Command::Ping).is_ok();
    println!("En marcha:          {}", if running { "sí" } else { "no" });
    println!("Archivos:           {}", counts.files);
    println!("Con texto:          {}", counts.readable);
    println!("Por leer:           {}", counts.pending_text);
    println!("Pendientes de OCR:  {}", counts.pending_ocr);
    println!("No se pudo leer:    {}", counts.failed);
    println!("Índice:             {}", paths::index_file().display());
    println!("Configuración:      {}", paths::config_file().display());
    Ok(ExitCode::SUCCESS)
}

fn existing_index() -> Result<Store> {
    let path = paths::index_file();
    if !path.exists() {
        bail!("todavía no hay índice; abre Lupa una vez para crearlo");
    }
    // Nunca `open`: preguntar no puede crear, cambiar ni borrar nada.
    Store::open_read_only(&path)
}
