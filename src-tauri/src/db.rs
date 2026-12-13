//! Модуль работы с базой данных SQLite и общим состоянием приложения.

use std::collections::HashMap;
use std::sync::Mutex;

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use tauri::State;
use tokio::sync::watch;

use crate::logger::AppLogger;

/// Глобальное состояние приложения, доступное всем Tauri-командам.
pub struct AppState {
    /// Подключение к локальной SQLite БД (используется только для коротких синхронных операций,
    /// никогда не удерживается через точки `.await`).
    pub db: Mutex<Connection>,
    /// Активные задачи генерации / анализа по `chat_id` для поддержки отмены через `watch`.
    pub active: Mutex<HashMap<String, watch::Sender<bool>>>,
    /// Переиспользуемый HTTP-клиент с пулом соединений для запросов к Ollama.
    pub http: reqwest::Client,
}

/// RAII-обёртка, регистрирующая активную задачу чата в `AppState::active`
/// и гарантирующая её удаление при завершении, ошибке или отмене.
pub struct ActiveTaskGuard<'a> {
    active: &'a Mutex<HashMap<String, watch::Sender<bool>>>,
    chat_id: String,
}

impl<'a> ActiveTaskGuard<'a> {
    /// Регистрирует новую задачу для `chat_id`. Возвращает ошибку, если в этом чате
    /// уже выполняется другая операция.
    pub fn acquire(
        active: &'a Mutex<HashMap<String, watch::Sender<bool>>>,
        chat_id: &str,
        busy_message: &str,
    ) -> Result<(Self, watch::Receiver<bool>), String> {
        let (tx, rx) = watch::channel(false);
        let mut map = active.lock().map_err(err_str)?;
        if map.contains_key(chat_id) {
            return Err(busy_message.into());
        }
        map.insert(chat_id.to_string(), tx);
        Ok((
            Self {
                active,
                chat_id: chat_id.to_string(),
            },
            rx,
        ))
    }
}

impl Drop for ActiveTaskGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut map) = self.active.lock() {
            map.remove(&self.chat_id);
        }
    }
}

/// Запись чата, передаваемая на фронтенд.
#[derive(Debug, Clone, Serialize)]
pub struct Chat {
    pub id: String,
    pub title: String,
    pub model: String,
    pub temperature: f64,
    pub context: i64,
}

/// Сообщение в истории чата.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Message {
    pub role: String,
    pub content: String,
    #[serde(default)]
    pub status: String,
    /// Имя инструмента для `role == "tool"` или тип системной заметки.
    #[serde(default)]
    pub tool_name: String,
}

/// Настройки подключения к Ollama, параметры генерации по умолчанию и путь к TShark.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Settings {
    pub url: String,
    pub model: String,
    pub temperature: f64,
    pub context: i64,
    pub max_tokens: i64,
    /// Пользовательский путь к `tshark.exe` (пустая строка = автопоиск).
    #[serde(default)]
    pub tshark_path: String,
}

/// Событие стриминга или статуса, отправляемое во фронтенд через Tauri Event `generation`.
#[derive(Debug, Clone, Serialize)]
pub struct StreamEvent {
    pub chat_id: String,
    pub kind: String,
    pub content: String,
}

/// Контекст чата из БД, необходимый для очередного шага модели или агента.
pub struct ChatRuntimeContext {
    pub config: Settings,
    pub model: String,
    pub temperature: f64,
    pub context: i64,
    pub summary: String,
    pub covered_id: i64,
    pub history: Vec<(i64, Message)>,
}

/// Преобразует любую ошибку с `Display` в строку для возврата из Tauri-команд.
pub fn err_str<E: std::fmt::Display>(error: E) -> String {
    error.to_string()
}

/// Создаёт таблицы/индексы SQLite при первом запуске и безопасно мигрирует старые БД.
pub fn init_database(db: &Connection) -> Result<(), Box<dyn std::error::Error>> {
    db.execute_batch(
        "
        PRAGMA foreign_keys = ON;
        CREATE TABLE IF NOT EXISTS chats (
            id TEXT PRIMARY KEY,
            title TEXT NOT NULL,
            model TEXT NOT NULL,
            temperature REAL NOT NULL,
            context INTEGER NOT NULL,
            summary TEXT NOT NULL DEFAULT '',
            covered_id INTEGER NOT NULL DEFAULT 0,
            updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
        );
        CREATE TABLE IF NOT EXISTS messages (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            chat_id TEXT NOT NULL REFERENCES chats(id) ON DELETE CASCADE,
            role TEXT NOT NULL,
            content TEXT NOT NULL,
            status TEXT NOT NULL,
            tool_name TEXT NOT NULL DEFAULT ''
        );
        CREATE INDEX IF NOT EXISTS idx_messages_chat_id ON messages(chat_id, id);
        CREATE TABLE IF NOT EXISTS settings (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );
        ",
    )?;

    // Миграция для уже существующих баз данных без колонки `tool_name`.
    let has_tool_name: i64 = db.query_row(
        "SELECT COUNT(*) FROM pragma_table_info('messages') WHERE name = 'tool_name'",
        [],
        |row| row.get(0),
    )?;
    if has_tool_name == 0 {
        db.execute(
            "ALTER TABLE messages ADD COLUMN tool_name TEXT NOT NULL DEFAULT ''",
            [],
        )?;
    }

    let defaults = Settings {
        url: "http://192.168.0.19:11434".into(),
        model: "eriktonon/qwen3.8-uncensored:9b".into(),
        temperature: 0.6,
        context: 4096,
        max_tokens: 1024,
        tshark_path: String::new(),
    };

    db.execute(
        "INSERT OR IGNORE INTO settings(key, value) VALUES('config', ?1)",
        [serde_json::to_string(&defaults)?],
    )?;

    Ok(())
}

/// Читает текущие настройки из таблицы `settings`.
pub fn load_settings(db: &Connection) -> Result<Settings, String> {
    let raw: String = db
        .query_row("SELECT value FROM settings WHERE key = 'config'", [], |row| {
            row.get(0)
        })
        .map_err(err_str)?;
    serde_json::from_str(&raw).map_err(err_str)
}

/// Сохраняет сериализованные настройки в таблицу `settings`.
pub fn save_settings_to_db(db: &Connection, config: &Settings) -> Result<(), String> {
    let serialized = serde_json::to_string(config).map_err(err_str)?;
    db.execute(
        "UPDATE settings SET value = ?1 WHERE key = 'config'",
        [serialized],
    )
    .map_err(err_str)?;
    Ok(())
}

/// Добавляет сообщение пользователя в чат и при первом сообщении формирует заголовок чата.
pub fn append_user_message(db: &Connection, chat_id: &str, text: &str) -> Result<(), String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err("Введите сообщение".into());
    }

    append_message(db, chat_id, "user", trimmed, "complete")?;

    db.execute(
        "UPDATE chats
         SET title = CASE WHEN title = 'Новый чат' THEN substr(?1, 1, 55) ELSE title END,
             updated_at = CURRENT_TIMESTAMP
         WHERE id = ?2",
        params![trimmed, chat_id],
    )
    .map_err(err_str)?;

    Ok(())
}

/// Добавляет обычное сообщение (`user` или `assistant`) в таблицу `messages`.
pub fn append_message(
    db: &Connection,
    chat_id: &str,
    role: &str,
    content: &str,
    status: &str,
) -> Result<(), String> {
    append_message_with_tool(db, chat_id, role, "", content, status)
}

/// Добавляет сообщение с указанием `tool_name` (для результатов инструментов и решений пользователя).
pub fn append_message_with_tool(
    db: &Connection,
    chat_id: &str,
    role: &str,
    tool_name: &str,
    content: &str,
    status: &str,
) -> Result<(), String> {
    db.execute(
        "INSERT INTO messages(chat_id, role, content, status, tool_name) VALUES(?1, ?2, ?3, ?4, ?5)",
        params![chat_id, role, content, status, tool_name],
    )
    .map_err(err_str)?;
    Ok(())
}

/// Загружает параметры чата и все сообщения после последнего сжатия (`covered_id`).
pub fn load_chat_context(db: &Connection, chat_id: &str) -> Result<ChatRuntimeContext, String> {
    let config = load_settings(db)?;
    let (model, temperature, context, summary, covered_id): (String, f64, i64, String, i64) = db
        .query_row(
            "SELECT model, temperature, context, summary, covered_id FROM chats WHERE id = ?1",
            [chat_id],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            },
        )
        .map_err(err_str)?;

    let mut stmt = db
        .prepare(
            "SELECT id, role, content, status, tool_name
             FROM messages
             WHERE chat_id = ?1 AND id > ?2
             ORDER BY id",
        )
        .map_err(err_str)?;

    let history = stmt
        .query_map(params![chat_id, covered_id], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                Message {
                    role: row.get(1)?,
                    content: row.get(2)?,
                    status: row.get(3)?,
                    tool_name: row.get(4)?,
                },
            ))
        })
        .map_err(err_str)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(err_str)?;

    Ok(ChatRuntimeContext {
        config,
        model,
        temperature,
        context,
        summary,
        covered_id,
        history,
    })
}

/// Возвращает список чатов, отсортированный по времени последнего обновления.
#[tauri::command]
pub fn list_chats(state: State<AppState>, logger: State<AppLogger>) -> Result<Vec<Chat>, String> {
    let db = state.db.lock().map_err(err_str)?;
    let mut stmt = db
        .prepare(
            "SELECT id, title, model, temperature, context
             FROM chats
             ORDER BY updated_at DESC, rowid DESC",
        )
        .map_err(|e| {
            let msg = err_str(e);
            logger.error("DB", "Не удалось подготовить запрос списка чатов", Some(msg.clone()));
            msg
        })?;

    let rows = stmt
        .query_map([], |row| {
            Ok(Chat {
                id: row.get(0)?,
                title: row.get(1)?,
                model: row.get(2)?,
                temperature: row.get(3)?,
                context: row.get(4)?,
            })
        })
        .map_err(err_str)?;

    rows.collect::<Result<Vec<_>, _>>().map_err(err_str)
}

/// Создаёт новый чат с текущими параметрами модели и контекста из настроек.
#[tauri::command]
pub fn create_chat(state: State<AppState>, logger: State<AppLogger>) -> Result<String, String> {
    let db = state.db.lock().map_err(err_str)?;
    let config = load_settings(&db)?;
    let id = uuid::Uuid::new_v4().to_string();

    db.execute(
        "INSERT INTO chats(id, title, model, temperature, context) VALUES(?1, 'Новый чат', ?2, ?3, ?4)",
        params![id, config.model, config.temperature, config.context],
    )
    .map_err(|e| {
        let msg = err_str(e);
        logger.error("DB", "Ошибка создания чата", Some(msg.clone()));
        msg
    })?;

    logger.info(
        "DB",
        format!("Создан чат {id}"),
        Some(format!(
            "model={}, temperature={}, context={}",
            config.model, config.temperature, config.context
        )),
    );

    Ok(id)
}

/// Переименовывает существующий чат.
#[tauri::command]
pub fn rename_chat(
    state: State<AppState>,
    logger: State<AppLogger>,
    id: String,
    title: String,
) -> Result<(), String> {
    let trimmed = title.trim();
    if trimmed.is_empty() {
        return Err("Название не может быть пустым".into());
    }

    state
        .db
        .lock()
        .map_err(err_str)?
        .execute(
            "UPDATE chats SET title = ?1 WHERE id = ?2",
            params![trimmed, id],
        )
        .map_err(|e| {
            let msg = err_str(e);
            logger.error("DB", format!("Ошибка переименования чата {id}"), Some(msg.clone()));
            msg
        })?;

    logger.info("DB", format!("Чат {id} переименован в «{trimmed}»"), None);
    Ok(())
}

/// Удаляет чат и каскадно всю его историю, если в нём не идёт генерация.
#[tauri::command]
pub fn delete_chat(
    state: State<AppState>,
    logger: State<AppLogger>,
    id: String,
) -> Result<(), String> {
    if state.active.lock().map_err(err_str)?.contains_key(&id) {
        logger.warn("DB", format!("Попытка удалить активный чат {id}"), None);
        return Err("Сначала остановите генерацию".into());
    }

    state
        .db
        .lock()
        .map_err(err_str)?
        .execute("DELETE FROM chats WHERE id = ?1", [id.clone()])
        .map_err(|e| {
            let msg = err_str(e);
            logger.error("DB", format!("Ошибка удаления чата {id}"), Some(msg.clone()));
            msg
        })?;

    logger.info("DB", format!("Чат {id} удалён"), None);
    Ok(())
}

/// Возвращает полную историю сообщений выбранного чата (включая сообщения до сжатия).
#[tauri::command]
pub fn get_messages(state: State<AppState>, id: String) -> Result<Vec<Message>, String> {
    let db = state.db.lock().map_err(err_str)?;
    let mut stmt = db
        .prepare(
            "SELECT role, content, status, tool_name FROM messages WHERE chat_id = ?1 ORDER BY id",
        )
        .map_err(err_str)?;

    let rows = stmt
        .query_map([id], |row| {
            Ok(Message {
                role: row.get(0)?,
                content: row.get(1)?,
                status: row.get(2)?,
                tool_name: row.get(3)?,
            })
        })
        .map_err(err_str)?;

    rows.collect::<Result<Vec<_>, _>>().map_err(err_str)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup_memory_db() -> Connection {
        let db = Connection::open_in_memory().unwrap();
        init_database(&db).unwrap();
        db
    }

    #[test]
    fn initializes_schema_and_default_settings() {
        let db = setup_memory_db();
        let cfg = load_settings(&db).unwrap();
        assert_eq!(cfg.context, 4096);
        assert_eq!(cfg.max_tokens, 1024);
        assert_eq!(cfg.tshark_path, "");
    }

    #[test]
    fn sets_title_only_on_first_user_message_and_tracks_covered_id() {
        let db = setup_memory_db();
        db.execute(
            "INSERT INTO chats(id, title, model, temperature, context) VALUES('c1', 'Новый чат', 'm', 0.5, 4096)",
            [],
        )
        .unwrap();

        append_user_message(&db, "c1", "  Первое сообщение  ").unwrap();
        append_message(&db, "c1", "assistant", "Ответ", "complete").unwrap();
        append_user_message(&db, "c1", "Второе сообщение").unwrap();

        let title: String = db
            .query_row("SELECT title FROM chats WHERE id = 'c1'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(title, "Первое сообщение");

        let ctx = load_chat_context(&db, "c1").unwrap();
        assert_eq!(ctx.history.len(), 3);

        let second_id = ctx.history[1].0;
        db.execute(
            "UPDATE chats SET summary = 'Кратко', covered_id = ?1 WHERE id = 'c1'",
            [second_id],
        )
        .unwrap();

        let ctx_after = load_chat_context(&db, "c1").unwrap();
        assert_eq!(ctx_after.summary, "Кратко");
        assert_eq!(ctx_after.history.len(), 1);
        assert_eq!(ctx_after.history[0].1.content, "Второе сообщение");
    }
}
