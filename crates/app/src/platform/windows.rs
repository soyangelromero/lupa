use std::cell::RefCell;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command as Process;
use std::sync::OnceLock;
use std::sync::mpsc::{Sender, channel};

use anyhow::{Context, Result};
use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, MSG, PostThreadMessageW, TranslateMessage, WM_APP,
};

use super::{Notify, TrayLabels};
use crate::ipc::Command;

pub const OWNS_SHORTCUT: bool = true;

/// Sin esto, `lupa search` no escribiría nada en la terminal que lo lanza.
pub fn attach_console() {
    // SAFETY: sin punteros; si no hay consola a la que unirse, no hace nada.
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

/// Windows recupera por su cuenta la memoria que no se usa.
pub fn release_memory() {}

enum Request {
    Shortcut(String, Sender<bool>),
    Labels(TrayLabels),
}

struct Mailbox {
    thread: u32,
    requests: Sender<Request>,
}

static MAILBOX: OnceLock<Mailbox> = OnceLock::new();

/// La bandeja y el atajo exigen un hilo con bucle de mensajes de Windows, y
/// solo se pueden tocar desde él. Devuelve si el atajo ha quedado registrado.
pub fn start(notify: Notify, labels: TrayLabels, shortcut: &str) -> bool {
    let shortcut = shortcut.to_owned();
    let (requests, inbox) = channel::<Request>();
    let (ready, started) = channel();

    let spawned = std::thread::Builder::new().name("lupa-bandeja".into()).spawn(move || {
        let hotkeys = GlobalHotKeyManager::new()
            .inspect_err(|err| tracing::warn!("sin atajo global: {err}"))
            .ok();
        let current: RefCell<Option<HotKey>> = RefCell::new(None);
        let assign = |text: &str| -> bool {
            let (Some(manager), Ok(new)) = (&hotkeys, text.parse::<HotKey>()) else {
                return false;
            };
            let mut current = current.borrow_mut();
            if *current == Some(new) {
                return true;
            }
            // Primero el nuevo: si está ocupado se conserva el anterior.
            if manager.register(new).is_err() {
                return false;
            }
            if let Some(old) = current.replace(new) {
                let _ = manager.unregister(old);
            }
            true
        };
        let assigned = assign(&shortcut);
        if !assigned {
            tracing::warn!("no se pudo registrar el atajo {shortcut}");
        }
        // Antes de la bandeja, que al iniciar sesión puede hacerse esperar.
        // SAFETY: sin punteros.
        let thread = unsafe { windows::Win32::System::Threading::GetCurrentThreadId() };
        let _ = ready.send((thread, assigned));

        let open = MenuItem::new(labels.open, true, None);
        let quit = MenuItem::new(labels.quit, true, None);
        let menu = Menu::new();
        let _ = menu.append_items(&[&open, &PredefinedMenuItem::separator(), &quit]);
        let icon = image::load_from_memory(include_bytes!("../../assets/tray.png"))
            .ok()
            .map(|i| i.to_rgba8())
            .and_then(|i| {
                let (w, h) = i.dimensions();
                tray_icon::Icon::from_rgba(i.into_raw(), w, h).ok()
            });
        let mut builder = TrayIconBuilder::new()
            .with_tooltip("Lupa")
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false);
        if let Some(icon) = icon {
            builder = builder.with_icon(icon);
        }
        let _tray =
            builder.build().inspect_err(|err| tracing::warn!("sin icono en la bandeja: {err}"));

        let mut msg = MSG::default();
        // SAFETY: bucle de mensajes estándar, con `msg` vivo todo el tiempo.
        while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            while let Ok(request) = inbox.try_recv() {
                match request {
                    Request::Shortcut(text, answer) => {
                        let _ = answer.send(assign(&text));
                    }
                    Request::Labels(labels) => {
                        open.set_text(labels.open);
                        quit.set_text(labels.quit);
                    }
                }
            }
            while let Ok(event) = GlobalHotKeyEvent::receiver().try_recv() {
                if event.state == HotKeyState::Pressed {
                    notify(Command::Toggle);
                }
            }
            while let Ok(event) = MenuEvent::receiver().try_recv() {
                if event.id == *open.id() {
                    notify(Command::Show(None));
                } else if event.id == *quit.id() {
                    notify(Command::Quit);
                }
            }
            while let Ok(event) = TrayIconEvent::receiver().try_recv() {
                if let TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } = event
                {
                    notify(Command::Toggle);
                }
            }
        }
    });
    if spawned.is_ok()
        && let Ok((thread, assigned)) = started.recv()
    {
        let _ = MAILBOX.set(Mailbox { thread, requests });
        return assigned;
    }
    false
}

fn post(request: Request) {
    if let Some(mailbox) = MAILBOX.get()
        && mailbox.requests.send(request).is_ok()
    {
        // Un mensaje cualquiera, para que el bucle despierte y mire el buzón.
        // SAFETY: sin punteros; si el hilo ya no existe devuelve un error.
        unsafe {
            let _ = PostThreadMessageW(mailbox.thread, WM_APP, WPARAM(0), LPARAM(0));
        }
    }
}

pub fn set_tray_labels(labels: TrayLabels) {
    post(Request::Labels(labels));
}

pub fn set_shortcut(shortcut: &str) -> bool {
    let (answer, result) = channel();
    post(Request::Shortcut(shortcut.to_owned(), answer));
    result.recv_timeout(std::time::Duration::from_secs(2)).unwrap_or(false)
}

pub fn open(path: &Path) -> Result<()> {
    Process::new("explorer").arg(path).spawn().context("no se pudo abrir")?;
    Ok(())
}

pub fn reveal(path: &Path) -> Result<()> {
    // `explorer` interpreta sus argumentos a su manera; las comillas tienen que
    // ir justo así. Una ruta de Windows no puede contener comillas.
    Process::new("explorer")
        .raw_arg(format!("/select,\"{}\"", path.display()))
        .spawn()
        .context("no se pudo abrir el Explorador")?;
    Ok(())
}

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";

pub fn autostart() -> bool {
    windows_registry::CURRENT_USER.open(RUN_KEY).and_then(|key| key.get_string("Lupa")).is_ok()
}

pub fn set_autostart(enabled: bool) -> Result<()> {
    let key = windows_registry::CURRENT_USER.create(RUN_KEY)?;
    if enabled {
        let exe = std::env::current_exe()?;
        key.set_string("Lupa", format!("\"{}\" --background", exe.display()))?;
    } else if autostart() {
        key.remove_value("Lupa")?;
    }
    Ok(())
}

pub fn monospace_font() -> &'static str {
    "Consolas"
}
