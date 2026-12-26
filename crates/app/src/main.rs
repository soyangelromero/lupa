#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod cli;
mod format;
mod i18n;
mod ipc;
mod platform;
mod theme;
mod ui;

use std::process::ExitCode;

fn main() -> ExitCode {
    platform::attach_console();
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    // Los ayudantes que procesan PDF hablan por la salida estándar; no deben
    // hacer nada más.
    if let Some(code) = cli::helper(&args) {
        return code;
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_env("LUPA_LOG")
                .unwrap_or_else(|_| "lupa=info,lupa_core=info,error".into()),
        )
        .with_writer(std::io::stderr)
        .init();

    match cli::run(&args) {
        Ok(code) => code,
        Err(err) => {
            eprintln!("lupa: {err:#}");
            ExitCode::FAILURE
        }
    }
}
