//! Точка входа десктопного Tauri-приложения SecOps Studio.
//! Инициализирует локальную БД SQLite, сквозной журнал, HTTP-клиент, движок модулей и IPC-команды.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod db;
mod logger;
mod modules;
mod ollama;
mod pcap;
mod workspace;

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use rusqlite::Connection;
use tauri::Manager;

use db::{init_database, AppState};
use logger::AppLogger;
use modules::{resolve_modules_dir, ModuleState};
use workspace::WorkspaceState;

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&data_dir)?;

            let logger = AppLogger::new(data_dir.join("logs").join("secops-studio.log"));
            logger.attach_app_handle(app.handle().clone());

            let db_path = data_dir.join("studio.sqlite");
            let db = Connection::open(&db_path)?;
            init_database(&db)?;
            logger.info(
                "DB",
                format!("База данных открыта: {}", db_path.display()),
                None,
            );

            let http = reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(10))
                .build()?;

            let modules_dir = resolve_modules_dir(app.handle(), &data_dir);
            let module_state = ModuleState::load_from_dir(modules_dir, &logger);

            app.manage(logger);
            app.manage(module_state);
            app.manage(AppState {
                db: Mutex::new(db),
                active: Mutex::new(HashMap::new()),
                http,
            });
            app.manage(WorkspaceState {
                root: Mutex::new(None),
                proposals: Mutex::new(HashMap::new()),
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            // Журнал диагностики и ошибок
            logger::get_logs,
            logger::clear_logs,
            logger::get_log_file_path,
            logger::log_frontend_event,
            // Настройки и работа с Ollama API
            ollama::get_settings,
            ollama::save_settings,
            ollama::list_models,
            ollama::cancel_generation,
            ollama::generate,
            // Управление чатами и историей сообщений
            db::list_chats,
            db::create_chat,
            db::rename_chat,
            db::delete_chat,
            db::get_messages,
            // Координация PCAP-модулей
            pcap::plan_pcap,
            pcap::analyze_pcap,
            // Система подгружаемых модулей
            modules::list_tools,
            modules::get_modules_dir,
            modules::reload_modules,
            modules::toggle_module,
            modules::decide_cli_confirm,
            // Песочница рабочей папки и агентский цикл
            workspace::get_workspace,
            workspace::set_workspace,
            workspace::clear_workspace,
            workspace::pending_proposals,
            workspace::decide_proposal,
            workspace::workspace_turn,
        ])
        .run(tauri::generate_context!())
        .expect("Ошибка запуска приложения");
}
