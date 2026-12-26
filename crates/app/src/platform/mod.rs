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

/// El portapapeles vive lo que el proceso: en Wayland lo copiado desaparece con
/// quien lo ofreció, y la ventana de Lupa se cierra enseguida.
static CLIPBOARD: Mutex<Option<arboard::Clipboard>> = Mutex::new(None);

pub fn copy(text: String) -> anyhow::Result<()> {
    let mut clipboard = CLIPBOARD.lock().unwrap_or_else(|p| p.into_inner());
    if clipboard.is_none() {
        *clipboard = Some(arboard::Clipboard::new()?);
    }
    if let Some(clipboard) = clipboard.as_mut() {
        clipboard.set_text(text)?;
    }
    Ok(())
}
