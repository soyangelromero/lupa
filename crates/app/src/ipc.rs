//! Una sola instancia: las siguientes le pasan el recado y terminan. Así
//! funciona también el atajo de teclado, que ejecuta `lupa toggle`.

use std::fs::{File, TryLockError};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use anyhow::{Context, Result};
use interprocess::local_socket::prelude::*;
use interprocess::local_socket::{ListenerOptions, Name, Stream};
use serde::{Deserialize, Serialize};

/// Lo que se espera a que el otro extremo termine su parte.
const PATIENCE: Duration = Duration::from_secs(3);

/// Clientes a la vez. Cada uno dura milisegundos: si hay más, están colgados.
const MAX_CLIENTS: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Command {
    Ping,
    Toggle,
    Show(Option<String>),
    Hide,
    Rescan,
    Quit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unanswered {
    NotRunning,
    Busy,
}

impl std::fmt::Display for Unanswered {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(match self {
            Unanswered::NotRunning => "Lupa no está en marcha",
            Unanswered::Busy => "Lupa está en marcha, pero no responde",
        })
    }
}

impl std::error::Error for Unanswered {}

/// Carpeta que identifica a la instancia.
#[cfg(unix)]
fn home() -> PathBuf {
    // `XDG_RUNTIME_DIR` es privada de cada usuario; el socket hereda eso.
    std::env::var_os("LUPA_HOME")
        .or_else(|| std::env::var_os("XDG_RUNTIME_DIR"))
        .map(PathBuf::from)
        .unwrap_or_else(|| lupa_core::paths::index_file().with_file_name(""))
}

#[cfg(windows)]
fn home() -> PathBuf {
    lupa_core::paths::index_file().with_file_name("")
}

#[cfg(unix)]
fn name(home: &Path) -> Result<Name<'static>> {
    use interprocess::local_socket::GenericFilePath;
    Ok(home.join("lupa.sock").to_fs_name::<GenericFilePath>()?)
}

#[cfg(windows)]
fn name(home: &Path) -> Result<Name<'static>> {
    use interprocess::local_socket::GenericNamespaced;
    use std::hash::{DefaultHasher, Hash, Hasher};
    // La ruta del índice distingue a cada usuario del equipo.
    let mut hasher = DefaultHasher::new();
    home.join("index.db").hash(&mut hasher);
    Ok(format!("lupa-{:x}", hasher.finish()).to_ns_name::<GenericNamespaced>()?)
}

pub fn send(command: &Command) -> Result<(), Unanswered> {
    send_to(&home(), command, PATIENCE)
}

fn send_to(home: &Path, command: &Command, patience: Duration) -> Result<(), Unanswered> {
    let (Ok(name), Ok(line)) = (name(home), serde_json::to_string(command)) else {
        return Err(Unanswered::NotRunning);
    };
    // En un hilo aparte porque las tuberías de Windows no admiten plazos.
    let (done, answer) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = done.send(exchange(name, &line));
    });
    match answer.recv_timeout(patience) {
        Ok(Ok(true)) => Ok(()),
        // Nadie escucha, o quien escuchaba se estaba yendo.
        Ok(_) => Err(Unanswered::NotRunning),
        Err(_) => Err(Unanswered::Busy),
    }
}

fn exchange(name: Name<'static>, line: &str) -> std::io::Result<bool> {
    let mut stream = BufReader::new(Stream::connect(name)?);
    stream.get_mut().write_all(format!("{line}\n").as_bytes())?;
    let mut answer = String::new();
    stream.read_line(&mut answer)?;
    Ok(answer.trim() == "ok")
}

/// Reserva el puesto de instancia única, que dura lo que el archivo devuelto.
/// `None` si ya lo tiene otra, aunque no conteste: solo quien lo consigue puede
/// dar por abandonado el punto de escucha que haya.
pub fn claim() -> Result<Option<File>> {
    claim_in(&home())
}

fn claim_in(home: &Path) -> Result<Option<File>> {
    std::fs::create_dir_all(home)?;
    let path = home.join("lupa.lock");
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .with_context(|| format!("no se pudo abrir {}", path.display()))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(err)) => {
            // Hay discos de red sin cerrojos; mejor arrancar que no hacerlo.
            tracing::warn!("sin cerrojo de instancia única: {err}");
            Ok(Some(file))
        }
    }
}

/// Escucha en un hilo propio. Hay que tener el puesto de [`claim`].
pub fn listen(on_command: impl Fn(Command) + Send + Sync + 'static) -> Result<()> {
    listen_in(&home(), on_command)
}

fn listen_in(home: &Path, on_command: impl Fn(Command) + Send + Sync + 'static) -> Result<()> {
    let listener = ListenerOptions::new().name(name(home)?).try_overwrite(true).create_sync()?;
    let on_command = Arc::new(on_command);
    std::thread::Builder::new().name("lupa-recados".into()).spawn(move || {
        for stream in listener.incoming().filter_map(Result::ok) {
            // Cada cliente en su hilo: uno que se quede a medias no hace
            // esperar a los demás.
            if Arc::strong_count(&on_command) > MAX_CLIENTS {
                continue;
            }
            let on_command = on_command.clone();
            let _ = std::thread::Builder::new()
                .name("lupa-recado".into())
                .spawn(move || attend(stream, &*on_command));
        }
    })?;
    Ok(())
}

fn attend(stream: Stream, on_command: &dyn Fn(Command)) {
    // Windows no los admite: allí un cliente colgado retiene su hilo hasta que
    // termina.
    let _ = stream.set_recv_timeout(Some(PATIENCE));
    let _ = stream.set_send_timeout(Some(PATIENCE));
    let mut stream = BufReader::new(stream);
    let mut line = String::new();
    if (&mut stream).take(16 * 1024).read_line(&mut line).is_err() {
        return;
    }
    let Ok(command) = serde_json::from_str(&line) else { return };
    let mut confirm = || stream.get_mut().write_all(b"ok\n");
    match command {
        Command::Ping => drop(confirm()),
        // Después no queda quien conteste.
        Command::Quit => {
            let _ = confirm();
            on_command(command);
        }
        // Antes de contestar: dos órdenes seguidas llegan en su orden.
        _ => {
            on_command(command);
            let _ = confirm();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::time::Instant;

    use super::*;

    const SHORT: Duration = Duration::from_millis(300);

    fn server(home: &Path) -> Arc<Mutex<Vec<Command>>> {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        listen_in(home, move |command| log.lock().unwrap().push(command)).unwrap();
        seen
    }

    #[test]
    fn a_stuck_client_does_not_hold_the_others() {
        let home = tempfile::tempdir().unwrap();
        let seen = server(home.path());
        let mut stuck: Vec<Stream> = Vec::new();
        for _ in 0..3 {
            let mut stream = Stream::connect(name(home.path()).unwrap()).unwrap();
            stream.write_all(b"\"tog").unwrap();
            stuck.push(stream);
        }
        let started = Instant::now();
        for command in [Command::Ping, Command::Toggle, Command::Show(Some("a".into()))] {
            assert_eq!(send_to(home.path(), &command, PATIENCE), Ok(()));
        }
        assert!(started.elapsed() < PATIENCE, "nadie esperó a los colgados");
        assert_eq!(*seen.lock().unwrap(), [Command::Toggle, Command::Show(Some("a".into()))]);
    }

    #[test]
    fn a_silent_instance_is_busy_not_gone() {
        let home = tempfile::tempdir().unwrap();
        assert_eq!(
            send_to(home.path(), &Command::Ping, SHORT),
            Err(Unanswered::NotRunning),
            "sin nadie escuchando"
        );
        // Acepta conexiones y no contesta nunca.
        let listener =
            ListenerOptions::new().name(name(home.path()).unwrap()).create_sync().unwrap();
        let started = Instant::now();
        assert_eq!(send_to(home.path(), &Command::Ping, SHORT), Err(Unanswered::Busy));
        assert!(started.elapsed() < SHORT * 5);
        drop(listener);
    }

    #[test]
    fn only_one_instance_gets_the_place() {
        let home = tempfile::tempdir().unwrap();
        let first = claim_in(home.path()).unwrap();
        assert!(first.is_some());
        assert!(claim_in(home.path()).unwrap().is_none());
        drop(first);
        assert!(claim_in(home.path()).unwrap().is_some());
    }

    #[cfg(unix)]
    #[test]
    fn an_abandoned_socket_is_replaced() {
        let home = tempfile::tempdir().unwrap();
        // Lo que deja un proceso que muere sin despedirse.
        drop(std::os::unix::net::UnixListener::bind(home.path().join("lupa.sock")).unwrap());
        assert_eq!(send_to(home.path(), &Command::Ping, SHORT), Err(Unanswered::NotRunning));
        server(home.path());
        assert_eq!(send_to(home.path(), &Command::Ping, PATIENCE), Ok(()));
    }
}
