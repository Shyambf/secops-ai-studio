//! Подсистема сквозного логирования (в файл на диске, в кольцевой буфер памяти и в UI в реальном времени).
//! Позволяет видеть каждую ошибку, задержку запроса, ответ Ollama, вызов инструмента и причину сбоев.

use std::collections::VecDeque;
use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use tauri::{Emitter, State};

use crate::db::err_str;

/// Максимальное число записей журнала в оперативной памяти (для мгновенной выдачи в UI).
const MAX_MEMORY_ENTRIES: usize = 1_000;
/// Максимальный размер файла лога до ротации при запуске (5 МБ).
const MAX_LOG_FILE_BYTES: u64 = 5 * 1024 * 1024;
/// Ограничение длины поля `details` для одной записи, чтобы огромные ответы не засоряли файл.
const MAX_DETAILS_CHARS: usize = 8_000;

/// Уровень серьёзности события журнала.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Debug,
    Info,
    Warn,
    Error,
}

impl LogLevel {
    fn as_tag(self) -> &'static str {
        match self {
            Self::Debug => "DEBUG",
            Self::Info => "INFO ",
            Self::Warn => "WARN ",
            Self::Error => "ERROR",
        }
    }

    fn from_str_lossy(raw: &str) -> Self {
        match raw.trim().to_lowercase().as_str() {
            "debug" => Self::Debug,
            "warn" | "warning" => Self::Warn,
            "error" | "err" => Self::Error,
            _ => Self::Info,
        }
    }
}

/// Структурированная запись журнала, передаваемая во фронтенд.
#[derive(Debug, Clone, Serialize)]
pub struct LogEntry {
    pub id: u64,
    pub timestamp: String,
    pub level: LogLevel,
    pub category: String,
    pub message: String,
    pub details: Option<String>,
}

struct LoggerInner {
    entries: VecDeque<LogEntry>,
    writer: Option<BufWriter<File>>,
}

/// Центральный логгер приложения. Доступен всем модулям через Tauri `State<AppLogger>`.
pub struct AppLogger {
    next_id: AtomicU64,
    file_path: PathBuf,
    inner: Mutex<LoggerInner>,
    app_handle: Mutex<Option<tauri::AppHandle>>,
}

impl AppLogger {
    /// Инициализирует логгер по пути к файлу. При превышении лимита размера выполняет простую ротацию.
    pub fn new(file_path: PathBuf) -> Self {
        if let Some(parent) = file_path.parent() {
            let _ = fs::create_dir_all(parent);
        }

        if let Ok(meta) = fs::metadata(&file_path) {
            if meta.len() > MAX_LOG_FILE_BYTES {
                let backup = file_path.with_extension("prev.log");
                let _ = fs::remove_file(&backup);
                let _ = fs::rename(&file_path, backup);
            }
        }

        let writer = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&file_path)
            .ok()
            .map(BufWriter::new);

        let logger = Self {
            next_id: AtomicU64::new(1),
            file_path,
            inner: Mutex::new(LoggerInner {
                entries: VecDeque::with_capacity(MAX_MEMORY_ENTRIES),
                writer,
            }),
            app_handle: Mutex::new(None),
        };

        logger.info("APP", "Логгер SecOps Studio инициализирован", None);
        logger
    }

    /// Привязывает `AppHandle` после создания окна, чтобы новые логи сразу уходили в UI.
    pub fn attach_app_handle(&self, handle: tauri::AppHandle) {
        if let Ok(mut slot) = self.app_handle.lock() {
            *slot = Some(handle);
        }
    }

    pub fn debug(&self, category: &str, message: impl Into<String>, details: Option<String>) {
        self.log(LogLevel::Debug, category, message, details);
    }

    pub fn info(&self, category: &str, message: impl Into<String>, details: Option<String>) {
        self.log(LogLevel::Info, category, message, details);
    }

    pub fn warn(&self, category: &str, message: impl Into<String>, details: Option<String>) {
        self.log(LogLevel::Warn, category, message, details);
    }

    pub fn error(&self, category: &str, message: impl Into<String>, details: Option<String>) {
        self.log(LogLevel::Error, category, message, details);
    }

    /// Записывает событие в память, в `.log`-файл и отправляет событие `"app-log"` во фронтенд.
    pub fn log(
        &self,
        level: LogLevel,
        category: &str,
        message: impl Into<String>,
        details: Option<String>,
    ) {
        let entry = LogEntry {
            id: self.next_id.fetch_add(1, Ordering::Relaxed),
            timestamp: format_utc_now(),
            level,
            category: category.to_string(),
            message: message.into(),
            details: details.map(|d| truncate_chars(&d, MAX_DETAILS_CHARS)),
        };

        if let Ok(mut guard) = self.inner.lock() {
            if guard.entries.len() >= MAX_MEMORY_ENTRIES {
                guard.entries.pop_front();
            }
            guard.entries.push_back(entry.clone());

            if let Some(writer) = guard.writer.as_mut() {
                let _ = writeln!(
                    writer,
                    "[{}] [{}] [{}] {}",
                    entry.timestamp,
                    entry.level.as_tag(),
                    entry.category,
                    entry.message
                );
                if let Some(ref extra) = entry.details {
                    for line in extra.lines() {
                        let _ = writeln!(writer, "    {line}");
                    }
                }
                let _ = writer.flush();
            }
        }

        // Отправляем событие в UI уже после освобождения мьютекса, чтобы избежать взаимоблокировок.
        let handle = self
            .app_handle
            .lock()
            .ok()
            .and_then(|guard| guard.clone());
        if let Some(app) = handle {
            let _ = app.emit("app-log", &entry);
        }
    }

    /// Возвращает снимок всех записей из кольцевого буфера.
    pub fn snapshot(&self) -> Vec<LogEntry> {
        self.inner
            .lock()
            .map(|guard| guard.entries.iter().cloned().collect())
            .unwrap_or_default()
    }

    /// Очищает журнал в памяти и пересоздаёт файл лога на диске.
    pub fn clear(&self) -> Result<(), String> {
        let mut guard = self.inner.lock().map_err(err_str)?;
        guard.entries.clear();
        guard.writer = None;

        let file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&self.file_path)
            .map_err(err_str)?;
        guard.writer = Some(BufWriter::new(file));
        drop(guard);

        self.info("APP", "Журнал очищен пользователем", None);
        Ok(())
    }

    pub fn file_path_string(&self) -> String {
        self.file_path.to_string_lossy().to_string()
    }
}

/// Безопасно обрезает строку по количеству Unicode-символов без разрыва суррогатов/UTF-8.
pub fn truncate_chars(text: &str, max_chars: usize) -> String {
    let mut out: String = text.chars().take(max_chars).collect();
    if text.chars().nth(max_chars).is_some() {
        out.push_str("\n… [обрезано для журнала]");
    }
    out
}

/// Форматирует текущее время UTC в ISO-8601 (`YYYY-MM-DDTHH:MM:SS.mmmZ`) без внешних зависимостей.
fn format_utc_now() -> String {
    let duration = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    format_unix_timestamp(duration.as_secs(), duration.subsec_millis())
}

fn format_unix_timestamp(total_secs: u64, millis: u32) -> String {
    let days = (total_secs / 86_400) as i64;
    let secs_of_day = total_secs % 86_400;
    let hour = secs_of_day / 3_600;
    let minute = (secs_of_day % 3_600) / 60;
    let second = secs_of_day % 60;

    // Алгоритм Говарда Хиннанта для преобразования числа дней от Unix-эпохи в дату григорианского календаря.
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if month <= 2 { 1 } else { 0 };

    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{millis:03}Z")
}

/// Возвращает накопленные записи журнала для отображения при открытии интерфейса.
#[tauri::command]
pub fn get_logs(logger: State<AppLogger>) -> Vec<LogEntry> {
    logger.snapshot()
}

/// Очищает журнал в памяти и на диске.
#[tauri::command]
pub fn clear_logs(logger: State<AppLogger>) -> Result<(), String> {
    logger.clear()
}

/// Возвращает полный путь к файлу журнала на диске.
#[tauri::command]
pub fn get_log_file_path(logger: State<AppLogger>) -> String {
    logger.file_path_string()
}

/// Записывает событие от фронтенда (например, необработанную ошибку JS или сбой IPC).
#[tauri::command]
pub fn log_frontend_event(
    logger: State<AppLogger>,
    level: String,
    category: String,
    message: String,
    details: Option<String>,
) {
    logger.log(
        LogLevel::from_str_lossy(&level),
        &category,
        message,
        details,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_unix_epoch_and_known_date() {
        assert_eq!(format_unix_timestamp(0, 0), "1970-01-01T00:00:00.000Z");
        // 2026-12-13T17:44:43.123Z -> проверим фиксированную дату 2024-02-29T12:34:56.789Z (високосный год)
        assert_eq!(
            format_unix_timestamp(1_709_210_096, 789),
            "2024-02-29T12:34:56.789Z"
        );
    }

    #[test]
    fn writes_to_disk_and_clears_buffer() {
        let log_path = std::env::temp_dir()
            .join(format!("secops-log-test-{}", uuid::Uuid::new_v4()))
            .join("test.log");

        let logger = AppLogger::new(log_path.clone());
        logger.warn("OLLAMA", "Тестовое предупреждение", Some("detail-line".into()));

        let entries = logger.snapshot();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[1].level, LogLevel::Warn);

        let disk = fs::read_to_string(&log_path).unwrap();
        assert!(disk.contains("Тестовое предупреждение"));
        assert!(disk.contains("detail-line"));

        logger.clear().unwrap();
        assert_eq!(logger.snapshot().len(), 1);

        let _ = fs::remove_dir_all(log_path.parent().unwrap());
    }
}
