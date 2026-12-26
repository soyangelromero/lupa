//! Una sola instancia: las siguientes le pasan el recado y terminan. Así
//! funciona también el atajo de teclado, que ejecuta `lupa toggle`.

use std::io::{BufRead, BufReader, Read, Write};

use anyhow::{Result, bail};
use interprocess::local_socket::prelude::*;
use interprocess::local_socket::{ListenerOptions, Name, Stream};
use serde::{Deserialize, Serialize};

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

#[cfg(unix)]
fn name() -> Result<Name<'static>> {
    use interprocess::local_socket::GenericFilePath;
    // `XDG_RUNTIME_DIR` es privada de cada usuario; el socket hereda eso.
    let dir = std::env::var_os("LUPA_HOME")
        .or_else(|| std::env::var_os("XDG_RUNTIME_DIR"))
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| lupa_core::paths::index_file().with_file_name(""));
    Ok(dir.join("lupa.sock").to_fs_name::<GenericFilePath>()?)
}

#[cfg(windows)]
fn name() -> Result<Name<'static>> {
    use interprocess::local_socket::GenericNamespaced;
    use std::hash::{DefaultHasher, Hash, Hasher};
    // La ruta del índice distingue a cada usuario del equipo.
    let mut hasher = DefaultHasher::new();
    lupa_core::paths::index_file().hash(&mut hasher);
    Ok(format!("lupa-{:x}", hasher.finish()).to_ns_name::<GenericNamespaced>()?)
}

pub fn send(command: &Command) -> Result<()> {
    let mut stream = BufReader::new(Stream::connect(name()?)?);
    let line = serde_json::to_string(command)? + "\n";
    stream.get_mut().write_all(line.as_bytes())?;
    let mut answer = String::new();
    stream.read_line(&mut answer)?;
    if answer.trim() != "ok" {
        bail!("la instancia en marcha no respondió");
    }
    Ok(())
}

/// Escucha en un hilo propio. Falla si otra instancia ya está escuchando.
pub fn listen(on_command: impl Fn(Command) + Send + 'static) -> Result<()> {
    if send(&Command::Ping).is_ok() {
        bail!("Lupa ya está en marcha");
    }
    // Nadie contesta: si el archivo existe, es de una sesión que murió.
    let listener = ListenerOptions::new().name(name()?).try_overwrite(true).create_sync()?;
    std::thread::Builder::new().name("lupa-recados".into()).spawn(move || {
        for stream in listener.incoming().filter_map(Result::ok) {
            let mut stream = BufReader::new(stream);
            let mut line = String::new();
            if (&mut stream).take(16 * 1024).read_line(&mut line).is_err() {
                continue;
            }
            if let Ok(command) = serde_json::from_str(&line) {
                let _ = stream.get_mut().write_all(b"ok\n");
                if command != Command::Ping {
                    on_command(command);
                }
            }
        }
    })?;
    Ok(())
}
