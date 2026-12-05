pub mod commands;
pub mod config;
pub mod db;
pub mod error;
pub mod extractors;
pub mod indexer;
pub mod ocr;
pub mod search;

use std::sync::{Arc, RwLock};

use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Emitter, Manager};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

use crate::commands::AppState;
use crate::config::AppConfig;
use crate::db::Database;
use crate::indexer::{IndexerService, WorkNotifier};
use crate::ocr::OcrService;

fn init_tracing() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("lupa=info,warn"));
    let _ = tracing_subscriber::fmt().with_env_filter(filter).try_init();
}

fn toggle_main_window(app: &tauri::AppHandle) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };

    let visible = window.is_visible().unwrap_or(false);
    if visible {
        if let Err(err) = window.hide() {
            tracing::warn!("Failed to hide main window: {err}");
        }
    } else {
        if let Err(err) = window.unminimize() {
            tracing::warn!("Failed to unminimize main window: {err}");
        }
        if let Err(err) = window.show() {
            tracing::warn!("Failed to show main window: {err}");
        }
        if let Err(err) = window.set_focus() {
            tracing::warn!("Failed to focus main window: {err}");
        }
        let _ = window.emit("lupa://focus-search", ());
    }
}

fn tray_labels(lang: &str) -> (&'static str, &'static str, &'static str, &'static str) {
    if crate::config::normalize_language(lang) == "es" {
        (
            "Mostrar / Ocultar Lupa",
            "Reescanear carpetas",
            "Salir",
            "Lupa — Buscador Local",
        )
    } else {
        (
            "Show / Hide Lupa",
            "Rescan folders",
            "Quit",
            "Lupa — Local Search",
        )
    }
}

fn build_tray_menu<R: tauri::Runtime, M: tauri::Manager<R>>(
    manager: &M,
    lang: &str,
) -> tauri::Result<Menu<R>> {
    let (toggle_label, rescan_label, quit_label, _) = tray_labels(lang);
    let toggle_item = MenuItem::with_id(manager, "toggle", toggle_label, true, None::<&str>)?;
    let rescan_item = MenuItem::with_id(manager, "rescan", rescan_label, true, None::<&str>)?;
    let quit_item = MenuItem::with_id(manager, "quit", quit_label, true, None::<&str>)?;
    Menu::with_items(manager, &[&toggle_item, &rescan_item, &quit_item])
}

pub fn update_tray_language(app: &tauri::AppHandle, lang: &str) {
    let (_, _, _, tooltip) = tray_labels(lang);
    if let Some(tray) = app.tray_by_id("lupa-tray") {
        if let Ok(menu) = build_tray_menu(app, lang) {
            let _ = tray.set_menu(Some(menu));
        }
        let _ = tray.set_tooltip(Some(tooltip));
    }
}

fn setup_tray(app: &tauri::App, lang: &str) -> Result<(), Box<dyn std::error::Error>> {
    let (_, _, _, tooltip) = tray_labels(lang);
    let menu = build_tray_menu(app, lang)?;

    let mut tray_builder = TrayIconBuilder::with_id("lupa-tray")
        .menu(&menu)
        .show_menu_on_left_click(false);

    if let Some(icon) = app.default_window_icon().cloned() {
        tray_builder = tray_builder.icon(icon);
    }

    tray_builder
        .tooltip(tooltip)
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                toggle_main_window(tray.app_handle());
            }
        })
        .on_menu_event(|app, event| match event.id.as_ref() {
            "toggle" => toggle_main_window(app),
            "rescan" => {
                if let Some(st) = app.try_state::<AppState>() {
                    if let Ok(cfg) = st.config.read().map(|g| g.clone()) {
                        let idx = Arc::clone(&st.indexer);
                        std::thread::spawn(move || {
                            let _ = idx.trigger_rescan(cfg);
                        });
                    }
                }
            }
            "quit" => {
                let app_handle = app.clone();
                if let Some(st) = app.try_state::<AppState>() {
                    let idx = Arc::clone(&st.indexer);
                    let ocr = Arc::clone(&st.ocr);
                    std::thread::spawn(move || {
                        idx.stop();
                        ocr.stop();
                        app_handle.exit(0);
                    });
                } else {
                    app.exit(0);
                }
            }
            _ => {}
        })
        .build(app)?;

    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    init_tracing();

    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, _shortcut, event| {
                    if event.state() == ShortcutState::Pressed {
                        toggle_main_window(app);
                    }
                })
                .build(),
        )
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            let config_path = data_dir.join("config.json");
            let db_path = data_dir.join("lupa.db");

            let config = AppConfig::load_or_default(&config_path)?;
            let initial_language = config.language.clone();
            let shortcut = config.shortcut.clone();
            let db = Database::open(&db_path)?;

            let ocr = Arc::new(OcrService::new(db.clone()));
            let ocr_for_hook = Arc::clone(&ocr);
            let notifier: WorkNotifier = Arc::new(move || ocr_for_hook.notify_new_work());

            let indexer = Arc::new(IndexerService::with_ocr_notifier(
                db.clone(),
                Some(notifier),
            ));
            indexer.start(config.clone());
            ocr.start(config.clone());

            app.manage(AppState {
                db,
                config: RwLock::new(config),
                config_path,
                indexer,
                ocr,
            });

            if let Err(err) = app.global_shortcut().register(shortcut.as_str()) {
                tracing::warn!("Failed to register global shortcut `{shortcut}`: {err}");
            }

            if let Err(err) = setup_tray(app, &initial_language) {
                tracing::warn!("System tray unavailable: {err}");
            }

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::search_files,
            commands::get_file_preview,
            commands::get_index_stats,
            commands::get_config,
            commands::update_config,
            commands::trigger_rescan,
            commands::get_indexer_status,
            commands::get_ocr_status,
            commands::pause_ocr,
            commands::resume_ocr,
            commands::open_file,
            commands::reveal_in_folder,
            commands::read_image_preview,
            commands::hide_window,
            commands::quit_app,
        ]);

    if let Err(err) = builder.run(tauri::generate_context!()) {
        tracing::error!("Error while running Lupa application: {err}");
    }
}
