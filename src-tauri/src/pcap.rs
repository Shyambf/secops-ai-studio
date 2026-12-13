//! Модуль координации анализа выбранных пользователем PCAP-файлов.
//!
//! Конкретные утилиты и флаги запуска (например, `tshark.exe`) не зашиты в этот файл —
//! они подгружаются из `modules/` через `ModuleState` (область видимости `ToolScope::Pcap`).

use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::State;

use crate::db::{
    append_message_with_tool, append_user_message, err_str, load_chat_context, ActiveTaskGuard,
    AppState,
};
use crate::logger::{truncate_chars, AppLogger};
use crate::modules::{extract_tool_calls, ModuleContext, ModuleState, ToolScope};
use crate::ollama::network_err;

/// Выбранный моделью PCAP-модуль и его аргументы.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlannedPcapCall {
    pub name: String,
    pub arguments: serde_json::Value,
}

/// Запрашивает у модели выбор доступного PCAP-модуля для прикреплённого файла.
#[tauri::command]
pub async fn plan_pcap(
    state: State<'_, AppState>,
    logger: State<'_, AppLogger>,
    modules: State<'_, ModuleState>,
    id: String,
    goal: String,
) -> Result<Option<PlannedPcapCall>, String> {
    let (_guard, mut rx) =
        ActiveTaskGuard::acquire(&state.active, &id, "Задача уже выполняется")?;

    let result = tokio::select! {
        res = plan_pcap_inner(&state, &logger, &modules, &id, &goal) => res,
        _ = rx.changed() => Err("Запрос остановлен".into()),
    };

    if let Err(ref err_msg) = result {
        logger.error("PCAP", format!("Ошибка этапа plan_pcap: {err_msg}"), None);
    }

    result
}

async fn plan_pcap_inner(
    state: &State<'_, AppState>,
    logger: &AppLogger,
    modules: &ModuleState,
    chat_id: &str,
    goal: &str,
) -> Result<Option<PlannedPcapCall>, String> {
    let tools = modules.schemas_for(&[ToolScope::Pcap]);
    if tools.is_empty() {
        return Err("В папке modules/ нет ни одного включённого PCAP-модуля".into());
    }

    let (base_url, model, context) = {
        let db = state.db.lock().map_err(err_str)?;
        let runtime = load_chat_context(&db, chat_id)?;
        (runtime.config.url, runtime.model, runtime.context)
    };

    let default_name = modules
        .first_enabled_name(ToolScope::Pcap)
        .unwrap_or_default();

    let request = serde_json::json!({
        "model": model,
        "stream": false,
        "think": false,
        "messages": [
            {
                "role": "system",
                "content": format!(
                    "A packet capture file has been selected by the user for read-only analysis. \
                     You MUST call one of the provided PCAP tools (e.g. `{default_name}`) before answering. Do not invent file contents."
                )
            },
            {
                "role": "user",
                "content": goal
            }
        ],
        "tools": tools,
        "options": {
            "num_ctx": context,
            "num_predict": 512,
            "temperature": 0.0
        }
    });

    logger.info(
        "PCAP",
        format!(
            "Этап планирования PCAP-модуля: модель={model}, доступно модулей={}, goal_chars={}",
            tools.len(),
            goal.chars().count()
        ),
        None,
    );

    let endpoint = format!("{}/api/chat", base_url.trim_end_matches('/'));
    let started = Instant::now();

    let response = state
        .http
        .post(&endpoint)
        .timeout(Duration::from_secs(180))
        .json(&request)
        .send()
        .await
        .map_err(network_err)?;

    let status = response.status();
    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        return Err(format!("Ollama вернула HTTP {status} при plan_pcap: {body}"));
    }

    let result: serde_json::Value = response.json().await.map_err(network_err)?;
    let elapsed_ms = started.elapsed().as_millis();

    if let Some(error) = result["error"].as_str() {
        return Err(error.into());
    }

    let message = &result["message"];
    let done_reason = result["done_reason"].as_str().unwrap_or("-");
    let eval_count = result["eval_count"].as_u64().unwrap_or(0);
    let content_preview = message["content"].as_str().unwrap_or("").trim();
    let thinking_preview = message["thinking"].as_str().unwrap_or("").trim();

    let (calls, used_fallback) = extract_tool_calls(message);
    if used_fallback {
        logger.warn(
            "PCAP",
            "9B-модель вернула вызов PCAP-модуля в тексте (`<tool_call>`/JSON), применён fallback-парсер",
            Some(truncate_chars(content_preview, 800)),
        );
    }

    logger.debug(
        "PCAP",
        format!(
            "Ответ plan_pcap за {elapsed_ms} мс: calls={}, done_reason={done_reason}, eval_count={eval_count}",
            calls.len()
        ),
        if content_preview.is_empty() && thinking_preview.is_empty() {
            None
        } else {
            Some(format!(
                "content={}\nthinking={}",
                truncate_chars(content_preview, 400),
                truncate_chars(thinking_preview, 400)
            ))
        },
    );

    if calls.is_empty() {
        logger.error(
            "PCAP",
            "Модель не вызвала ни один PCAP-модуль на этапе планирования",
            Some(format!(
                "done_reason={done_reason}, eval_count={eval_count}, content={}, thinking={}",
                truncate_chars(content_preview, 600),
                truncate_chars(thinking_preview, 600)
            )),
        );
        return Ok(None);
    }

    if calls.len() > 1 {
        return Err("Модель запросила несколько вызовов; поддерживается один".into());
    }

    let call = &calls[0];
    if !modules.contains_enabled(&call.name, ToolScope::Pcap) {
        return Err(format!(
            "Модель запросила неизвестный или отключённый PCAP-модуль: {}",
            call.name
        ));
    }

    Ok(Some(PlannedPcapCall {
        name: call.name.clone(),
        arguments: call.arguments.clone(),
    }))
}

/// Запускает выбранный PCAP-модуль через `ModuleState` и сохраняет `user` + `tool` в SQLite.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn analyze_pcap(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    logger: State<'_, AppLogger>,
    modules: State<'_, ModuleState>,
    id: String,
    path: String,
    goal: Option<String>,
    tool_name: Option<String>,
    tool_args: Option<serde_json::Value>,
) -> Result<String, String> {
    let (_guard, mut rx) =
        ActiveTaskGuard::acquire(&state.active, &id, "Задача уже выполняется")?;

    let input_path = PathBuf::from(&path);
    if !input_path.is_absolute() {
        return Err("Выберите файл по абсолютному пути".into());
    }

    // Убираем Windows-префикс `\\?\` для корректной передачи внешним CLI-утилитам.
    let canonical = dunce::canonicalize(&input_path).map_err(|e| format!("Файл недоступен: {e}"))?;
    let ext = canonical
        .extension()
        .and_then(|v| v.to_str())
        .unwrap_or("")
        .to_lowercase();

    if !canonical.is_file() || !matches!(ext.as_str(), "pcap" | "pcapng" | "cap") {
        return Err("Выберите файл .pcap, .pcapng или .cap".into());
    }

    let chosen_tool = tool_name
        .or_else(|| modules.first_enabled_name(ToolScope::Pcap))
        .ok_or("Не найден активный PCAP-модуль")?;

    if !modules.contains_enabled(&chosen_tool, ToolScope::Pcap) {
        return Err(format!("Модуль `{chosen_tool}` недоступен для PCAP"));
    }

    let tshark_path = {
        let db = state.db.lock().map_err(err_str)?;
        load_chat_context(&db, &id)?.config.tshark_path
    };

    let ctx = ModuleContext {
        app: &app,
        logger: &logger,
        chat_id: &id,
        workspace_root: None,
        proposals: None,
        pcap_path: Some(&canonical),
        tshark_path: Some(&tshark_path),
    };

    let args = tool_args.unwrap_or_else(|| serde_json::json!({}));
    let output = tokio::select! {
        res = modules.dispatch(&chosen_tool, &args, &ctx) => res?,
        _ = rx.changed() => return Err("Анализ PCAP остановлен".into()),
    };

    {
        let db = state.db.lock().map_err(err_str)?;
        if let Some(user_goal) = goal {
            append_user_message(&db, &id, &user_goal)?;
        }
        append_message_with_tool(&db, &id, "tool", &chosen_tool, &output.content, "complete")?;
    }

    Ok(output.content)
}

#[cfg(test)]
mod path_regression {
    use std::path::{Path, PathBuf};

    #[test]
    fn windows_extended_path_is_converted_for_tshark() {
        let file = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("Тестовый трафик.pcap");

        if !cfg!(windows) || !file.exists() {
            return;
        }

        let extended = std::fs::canonicalize(&file).unwrap();
        let fixed = dunce::canonicalize(extended).unwrap();
        assert!(
            !fixed.to_string_lossy().starts_with(r"\\?\"),
            "dunce должен убирать extended-префикс: {fixed:?}"
        );

        let tshark = Path::new(r"C:\Program Files\Wireshark\tshark.exe");
        if !tshark.is_file() {
            // На CI-раннерах Wireshark не установлен — достаточно проверки пути.
            return;
        }

        let output = std::process::Command::new(tshark)
            .args(["-n", "-r"])
            .arg(fixed)
            .args(["-c", "10000", "-q", "-z", "io,phs"])
            .output()
            .unwrap();

        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(String::from_utf8_lossy(&output.stdout).contains("frames:3"));
    }
}
