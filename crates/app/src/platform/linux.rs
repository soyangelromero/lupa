use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command as Process, Stdio};
use std::sync::OnceLock;

use anyhow::{Context, Result};
use ksni::blocking::{Handle, TrayMethods};
use ksni::menu::StandardItem;

use super::{Notify, TrayLabels};
use crate::ipc::Command;

/// El atajo lo gestiona el escritorio: Wayland no deja que una aplicación
/// escuche el teclado cuando no tiene el foco.
pub const OWNS_SHORTCUT: bool = false;

pub fn attach_console() {
    // Por defecto glibc reserva memoria aparte para casi cada hilo, y Lupa tiene
    // varios que apenas trabajan. Las imágenes van aparte: si no, tras leer unas
    // cuantas glibc se queda con su sitio.
    // SAFETY: solo ajusta parámetros, antes de crear ningún hilo.
    #[cfg(target_env = "gnu")]
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, 2);
        libc::mallopt(libc::M_MMAP_THRESHOLD, 1024 * 1024);
    }
}

/// Devuelve al sistema lo que se usó para la ventana y ya no hace falta.
pub fn release_memory() {
    // SAFETY: sin punteros; se puede llamar desde cualquier hilo.
    #[cfg(target_env = "gnu")]
    unsafe {
        libc::malloc_trim(0);
    }
}

struct Tray {
    notify: Notify,
    labels: TrayLabels,
}

impl ksni::Tray for Tray {
    fn id(&self) -> String {
        "lupa".into()
    }

    fn title(&self) -> String {
        "Lupa".into()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        let Ok(image) = image::load_from_memory(include_bytes!("../../assets/tray.png")) else {
            return Vec::new();
        };
        let rgba = image.to_rgba8();
        let (width, height) = (rgba.width() as i32, rgba.height() as i32);
        // El protocolo pide ARGB.
        let data = rgba.pixels().flat_map(|p| [p.0[3], p.0[0], p.0[1], p.0[2]]).collect();
        vec![ksni::Icon { width, height, data }]
    }

    fn activate(&mut self, _x: i32, _y: i32, _token: Option<String>) {
        (self.notify)(Command::Toggle);
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        let item = |label: &str, command: Command| {
            StandardItem {
                label: label.into(),
                activate: Box::new(move |tray: &mut Self, _token| (tray.notify)(command.clone())),
                ..Default::default()
            }
            .into()
        };
        vec![
            item(self.labels.open, Command::Show(None)),
            ksni::MenuItem::Separator,
            item(self.labels.quit, Command::Quit),
        ]
    }
}

static TRAY: OnceLock<Handle<Tray>> = OnceLock::new();

/// No todos los escritorios tienen bandeja; sin ella Lupa funciona igual.
/// Devuelve si el atajo funciona, que aquí no es cosa de Lupa.
pub fn start(notify: Notify, labels: TrayLabels, _shortcut: &str) -> bool {
    match (Tray { notify, labels }).assume_sni_available(true).spawn() {
        Ok(handle) => {
            let _ = TRAY.set(handle);
        }
        Err(err) => tracing::info!("sin icono en la bandeja: {err}"),
    }
    true
}

pub fn set_tray_labels(labels: TrayLabels) {
    if let Some(handle) = TRAY.get() {
        handle.update(|tray| tray.labels = labels);
    }
}

pub fn set_shortcut(_shortcut: &str) -> bool {
    true
}

pub fn open(path: &Path) -> Result<()> {
    detach(Process::new("xdg-open").arg(path))
}

pub fn reveal(path: &Path) -> Result<()> {
    // La interfaz estándar de los gestores de archivos: abre la carpeta y deja
    // el archivo seleccionado. Si nadie la atiende, se abre la carpeta y ya.
    let uri = format!("array:string:{}", file_uri(path));
    let shown = Process::new("dbus-send")
        .args(["--session", "--print-reply", "--reply-timeout=3000"])
        .args(["--dest=org.freedesktop.FileManager1", "/org/freedesktop/FileManager1"])
        .args(["org.freedesktop.FileManager1.ShowItems", &uri, "string:"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if shown {
        return Ok(());
    }
    open(path.parent().context("sin carpeta")?)
}

fn file_uri(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut out = String::from("file://");
    for &byte in path.as_os_str().as_bytes() {
        // La coma separa elementos en `dbus-send`, así que también se escapa.
        if byte.is_ascii_alphanumeric() || b"/-_.~".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Lanza un programa que debe seguir vivo aunque Lupa se cierre.
fn detach(cmd: &mut Process) -> Result<()> {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .with_context(|| format!("no se pudo ejecutar {:?}", cmd.get_program()))?;
    // Hay que recogerlo al terminar o quedaría como proceso zombi.
    std::thread::spawn(move || child.wait());
    Ok(())
}

fn autostart_file() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|h| h.join(".config")))
        .unwrap_or_default()
        .join("autostart/lupa.desktop")
}

pub fn autostart() -> bool {
    autostart_file().exists()
}

pub fn set_autostart(enabled: bool) -> Result<()> {
    let file = autostart_file();
    if !enabled {
        return match std::fs::remove_file(&file) {
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err.into()),
            _ => Ok(()),
        };
    }
    std::fs::create_dir_all(file.parent().context("sin carpeta")?)?;
    let exe = std::env::current_exe()?;
    std::fs::write(
        file,
        format!(
            "[Desktop Entry]\nType=Application\nName=Lupa\nExec=\"{}\" --background\nX-GNOME-Autostart-enabled=true\n",
            exe.display()
        ),
    )?;
    Ok(())
}

pub fn monospace_font() -> &'static str {
    static NAME: OnceLock<&'static str> = OnceLock::new();
    NAME.get_or_init(|| {
        Process::new("fc-match")
            .args(["-f", "%{family[0]}", "monospace"])
            .output()
            .ok()
            .and_then(|out| String::from_utf8(out.stdout).ok())
            .filter(|name| !name.is_empty())
            .map_or("DejaVu Sans Mono", |name| name.leak())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uris_escape_what_breaks_dbus_send() {
        assert_eq!(file_uri(Path::new("/a b/ñ,x.pdf")), "file:///a%20b/%C3%B1%2Cx.pdf");
    }
}
