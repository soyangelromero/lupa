//! Lo que cada sistema hace a su manera: bandeja, atajo global, abrir
//! archivos, arranque con la sesión.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::*;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;

use std::sync::Mutex;

use crate::i18n::Strings;
use crate::ipc::Command;

/// Avisa a la interfaz desde la bandeja o el atajo.
pub type Notify = std::sync::Arc<dyn Fn(Command) + Send + Sync>;

/// Textos de la bandeja, sueltos para poder cambiar de idioma en marcha.
#[derive(Clone, Copy)]
pub struct TrayLabels {
    pub open: &'static str,
    pub quit: &'static str,
}

impl From<&'static Strings> for TrayLabels {
    fn from(s: &'static Strings) -> Self {
        Self { open: s.tray_open, quit: s.tray_quit }
    }
}

/// Vive lo que el proceso: en Linux lo copiado desaparece con quien lo ofreció.
/// Al salir, [`keep_clipboard`] se lo deja a otro.
static CLIPBOARD: Mutex<Option<(arboard::Clipboard, String)>> = Mutex::new(None);

pub fn copy(text: String) -> anyhow::Result<()> {
    let mut slot = CLIPBOARD.lock().unwrap_or_else(|p| p.into_inner());
    let mut clipboard = match slot.take() {
        Some((clipboard, _)) => clipboard,
        None => arboard::Clipboard::new()?,
    };
    clipboard.set_text(text.clone())?;
    *slot = Some((clipboard, text));
    Ok(())
}

/// Orden interna: ofrece lo que llega por la entrada hasta que se copie otra
/// cosa.
#[cfg(target_os = "linux")]
pub const CLIPBOARD_COMMAND: &str = "__clipboard";

/// Antes de salir. Lo que se copió desde aquí se queda en un proceso mínimo, que
/// termina solo en cuanto alguien copia otra cosa.
#[cfg(target_os = "linux")]
pub fn keep_clipboard() {
    use std::io::Write;
    use std::process::Stdio;
    let mut clipboard = CLIPBOARD.lock().unwrap_or_else(|p| p.into_inner());
    let Some((mut clipboard, ours)) = clipboard.take() else { return };
    if !clipboard.get_text().is_ok_and(|now| now == ours) {
        return;
    }
    let handed = std::env::current_exe().and_then(|exe| {
        let mut child = std::process::Command::new(exe)
            .arg(CLIPBOARD_COMMAND)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        child.stdin.take().map_or(Ok(()), |mut pipe| pipe.write_all(ours.as_bytes()))
    });
    if let Err(err) = handed {
        tracing::warn!("lo copiado se pierde al salir: {err}");
    }
}

#[cfg(target_os = "linux")]
pub fn hold_clipboard() -> anyhow::Result<()> {
    use arboard::SetExtLinux;
    let text = std::io::read_to_string(std::io::stdin())?;
    Ok(arboard::Clipboard::new()?.set().wait().text(text)?)
}

/// Windows guarda lo copiado por su cuenta.
#[cfg(windows)]
pub fn keep_clipboard() {}
