//! Procesos auxiliares con tiempo límite.
//!
//! Los PDF se procesan en un proceso aparte (el propio ejecutable de Lupa): un
//! archivo malicioso o roto puede agotar la pila o no terminar nunca, y así
//! solo cae el ayudante.

use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};

pub fn run(mut cmd: Command, stdin: Option<Vec<u8>>, timeout: Duration) -> Result<Vec<u8>> {
    background(&mut cmd);
    cmd.stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child =
        cmd.spawn().with_context(|| format!("no se pudo ejecutar {:?}", cmd.get_program()))?;

    // Cada tubería en su hilo; si no, una llena bloquearía a las demás.
    if let (Some(data), Some(mut pipe)) = (stdin, child.stdin.take()) {
        std::thread::spawn(move || {
            let _ = pipe.write_all(&data);
        });
    }
    let stdout = drain(child.stdout.take());
    let stderr = drain(child.stderr.take());

    let deadline = Instant::now() + timeout;
    let mut pause = Duration::from_millis(2);
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            bail!("tardó más de {} s", timeout.as_secs());
        }
        std::thread::sleep(pause);
        pause = (pause * 2).min(Duration::from_millis(40));
    };

    let out = stdout.join().unwrap_or_default();
    if !status.success() {
        let err = stderr.join().unwrap_or_default();
        let err = String::from_utf8_lossy(&err);
        bail!("{status}: {}", err.lines().last().unwrap_or_default().trim());
    }
    Ok(out)
}

fn drain<R: Read + Send + 'static>(pipe: Option<R>) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut pipe) = pipe {
            let _ = pipe.read_to_end(&mut buf);
        }
        buf
    })
}

/// Prioridad baja, y sin ventana de consola en Windows. Quien ya la tenga baja
/// está indexando, y su ayudante cede el paso a todo lo demás.
#[cfg(target_os = "linux")]
fn background(cmd: &mut Command) {
    use std::os::unix::process::CommandExt;
    // SAFETY: sin punteros; en Linux es la prioridad de este hilo.
    let indexing = unsafe { libc::getpriority(libc::PRIO_PROCESS, 0) } >= 10;
    // SAFETY: entre fork y exec solo hay llamadas al sistema: ni se reserva
    // memoria ni se toman cerrojos.
    unsafe {
        cmd.pre_exec(move || {
            // Si Lupa se cierra, nadie espera ya el resultado.
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
            libc::nice(10);
            // Linux reparte la CPU por sesiones y la prioridad solo cuenta
            // dentro de cada una: el ayudante necesita la suya.
            if indexing && libc::setsid() != -1 {
                let file = libc::open(c"/proc/self/autogroup".as_ptr(), libc::O_WRONLY);
                if file != -1 {
                    libc::write(file, c"19".as_ptr().cast(), 2);
                    libc::close(file);
                }
            }
            Ok(())
        });
    }
}

#[cfg(all(unix, not(target_os = "linux")))]
fn background(cmd: &mut Command) {
    use std::os::unix::process::CommandExt;
    // SAFETY: `nice` es segura entre fork y exec.
    unsafe {
        cmd.pre_exec(|| {
            libc::nice(10);
            Ok(())
        });
    }
}

#[cfg(windows)]
fn background(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;
    cmd.creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS);
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn pipes_data_and_reports_failures() {
        let out = run(Command::new("cat"), Some(b"hola".to_vec()), Duration::from_secs(5));
        assert_eq!(out.unwrap(), b"hola");
        assert!(run(Command::new("false"), None, Duration::from_secs(5)).is_err());
    }

    #[test]
    fn kills_processes_that_hang() {
        let mut cmd = Command::new("sleep");
        cmd.arg("30");
        let started = Instant::now();
        assert!(run(cmd, None, Duration::from_millis(100)).is_err());
        assert!(started.elapsed() < Duration::from_secs(5));
    }
}
