//! Универсальная система подгружаемых модулей SecOps Studio.
//!
//! В коде Rust нет зашитых инструментов: каждый инструмент (работа с файлами, TShark,
//! пользовательские CLI-утилиты или скрипты) описывается отдельным файлом `modules/<id>/module.json`.
//! Движок отвечает за:
//! - загрузку и горячую перезагрузку манифестов из папки `modules/`;
//! - проверку доступности внешних утилит и формирование JSON-схем для Ollama;
//! - безопасный запуск `cli`-модулей (без shell, с валидацией аргументов и подтверждением запуска);
//! - вызов примитивов песочницы `sandbox_fs`;
//! - разбор ответов 9B-моделей (включая текстовый fallback `<tool_call>`).

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, RwLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::{Emitter, State};
use tokio::sync::oneshot;

use crate::db::{err_str, load_settings, AppState};
use crate::logger::{truncate_chars, AppLogger};
use crate::workspace::{
    create_edit_proposal, create_new_file_proposal, create_patch_proposal, list_directory,
    read_text, resolve, search_workspace_text, Proposal, MAX_WORKSPACE_FILE_BYTES,
};

/// Максимальная длина вывода инструмента по умолчанию, возвращаемого обратно модели.
const DEFAULT_MAX_OUTPUT_CHARS: usize = 6_000;
/// Максимальное число строк в компактной таблице CLI по умолчанию.
const DEFAULT_MAX_TABLE_ROWS: usize = 15;

/// Область видимости модуля: определяет, когда его JSON-схема передаётся модели.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ToolScope {
    Workspace,
    Pcap,
    Always,
}

impl ToolScope {
    pub fn label_ru(self) -> &'static str {
        match self {
            Self::Workspace => "Рабочая папка",
            Self::Pcap => "PCAP-файл",
            Self::Always => "Локально",
        }
    }
}

fn default_true() -> bool {
    true
}

fn default_timeout_sec() -> u64 {
    30
}

fn default_max_output_chars() -> usize {
    DEFAULT_MAX_OUTPUT_CHARS
}

fn default_max_len() -> usize {
    256
}

/// Правило проверки одного аргумента, переданного моделью в `cli`-модуль.
#[derive(Debug, Clone, Deserialize)]
pub struct ArgRule {
    pub preset: Option<String>,
    pub allowed_chars: Option<String>,
    #[serde(default = "default_max_len")]
    pub max_len: usize,
    #[serde(default)]
    pub allow_leading_dash: bool,
}

/// Один шаг запуска `cli`-модуля (позволяет собирать многошаговые конвейеры, например статистику + пакеты).
#[derive(Debug, Clone, Deserialize)]
pub struct CliStep {
    pub title: Option<String>,
    pub args: Vec<String>,
    #[serde(default)]
    pub optional: bool,
    #[serde(default)]
    pub compact_tables: bool,
    pub max_table_rows: Option<usize>,
    pub max_chars: Option<usize>,
}

/// Настройки запуска внешнего CLI-процесса или скрипта.
#[derive(Debug, Clone, Deserialize)]
pub struct CliRunnerConfig {
    pub executables: Vec<String>,
    pub missing_hint: Option<String>,
    #[serde(default = "default_timeout_sec")]
    pub timeout_sec: u64,
    #[serde(default = "default_max_output_chars")]
    pub max_output_chars: usize,
    #[serde(default = "default_true")]
    pub untrusted_output: bool,
    #[serde(default)]
    pub require_confirm: bool,
    pub header_note: Option<String>,
    #[serde(default)]
    pub arg_rules: HashMap<String, ArgRule>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub steps: Vec<CliStep>,
}

/// Тип исполнителя модуля.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RunnerConfig {
    /// Безопасная файловая операция внутри выбранной рабочей папки.
    SandboxFs { action: String },
    /// Внешняя программа или скрипт без вызова командной оболочки (shell).
    Cli(CliRunnerConfig),
}

impl RunnerConfig {
    fn kind_label(&self) -> &'static str {
        match self {
            Self::SandboxFs { .. } => "sandbox_fs",
            Self::Cli(_) => "cli",
        }
    }
}

/// Манифест модуля (`modules/<id>/module.json`).
#[derive(Debug, Clone, Deserialize)]
pub struct ModuleManifest {
    pub id: String,
    pub name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub description: String,
    pub model_description: String,
    pub access: String,
    pub scope: ToolScope,
    pub parameters: serde_json::Value,
    pub runner: RunnerConfig,
}

/// Загруженный модуль вместе с путями к его папке и манифесту.
#[derive(Debug, Clone)]
pub struct LoadedModule {
    pub manifest: ModuleManifest,
    pub dir: PathBuf,
    pub manifest_path: PathBuf,
}

/// Описание модуля для интерфейса настроек и проверки статуса бинарников.
#[derive(Debug, Clone, Serialize)]
pub struct ModuleInfo {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub description: String,
    pub access: String,
    pub scope: &'static str,
    pub runner_type: &'static str,
    pub available: bool,
    pub status_hint: Option<String>,
    pub source_path: String,
}

/// Событие запроса подтверждения запуска активного `cli`-модуля (`require_confirm: true`).
#[derive(Debug, Clone, Serialize)]
pub struct CliConfirmRequest {
    pub id: String,
    pub module_name: String,
    pub executable: String,
    pub command_preview: String,
}

/// Результат выполнения любого модуля.
pub struct ModuleOutput {
    pub content: String,
    pub notice_label: String,
    pub untrusted: bool,
}

/// Контекст выполнения модуля.
pub struct ModuleContext<'a> {
    pub app: &'a tauri::AppHandle,
    pub logger: &'a AppLogger,
    pub chat_id: &'a str,
    pub workspace_root: Option<&'a Path>,
    pub proposals: Option<&'a Mutex<HashMap<String, Proposal>>>,
    pub pcap_path: Option<&'a Path>,
    pub tshark_path: Option<&'a str>,
}

pub struct ModuleRegistryInner {
    pub modules_dir: PathBuf,
    pub modules: Vec<LoadedModule>,
    pub load_errors: Vec<String>,
}

/// Глобальное состояние системы модулей и ожидающих подтверждений запуска CLI.
pub struct ModuleState {
    pub inner: RwLock<ModuleRegistryInner>,
    pub cli_confirms: Mutex<HashMap<String, oneshot::Sender<bool>>>,
}

impl ModuleState {
    /// Загружает все модули из указанной папки при старте приложения.
    pub fn load_from_dir(modules_dir: PathBuf, logger: &AppLogger) -> Self {
        let state = Self {
            inner: RwLock::new(ModuleRegistryInner {
                modules_dir,
                modules: Vec::new(),
                load_errors: Vec::new(),
            }),
            cli_confirms: Mutex::new(HashMap::new()),
        };
        state.reload(logger);
        state
    }

    /// Перечитывает `modules/*/module.json` с диска без перезапуска приложения.
    pub fn reload(&self, logger: &AppLogger) -> (usize, Vec<String>) {
        let modules_dir = self
            .inner
            .read()
            .map(|g| g.modules_dir.clone())
            .unwrap_or_default();

        let (loaded, errors) = scan_modules_dir(&modules_dir);

        for err_msg in &errors {
            logger.error("MODULES", "Ошибка загрузки модуля", Some(err_msg.clone()));
        }

        let count = loaded.len();
        if let Ok(mut guard) = self.inner.write() {
            guard.modules = loaded;
            guard.load_errors = errors.clone();
        }

        logger.info(
            "MODULES",
            format!(
                "Загружено модулей: {count} из {}",
                modules_dir.display()
            ),
            if errors.is_empty() {
                None
            } else {
                Some(errors.join("\n"))
            },
        );

        (count, errors)
    }

    /// Возвращает список всех модулей со статусом доступности для экрана настроек.
    pub fn list_infos(&self, custom_tshark_path: Option<&str>) -> Vec<ModuleInfo> {
        let Ok(guard) = self.inner.read() else {
            return Vec::new();
        };

        guard
            .modules
            .iter()
            .map(|item| {
                let m = &item.manifest;
                let (available, status_hint) = match &m.runner {
                    RunnerConfig::SandboxFs { .. } => (true, None),
                    RunnerConfig::Cli(cli) => {
                        match resolve_cli_executable(cli, &item.dir, custom_tshark_path) {
                            Ok(path) => (true, Some(path.to_string_lossy().to_string())),
                            Err(err_hint) => (false, Some(err_hint)),
                        }
                    }
                };

                ModuleInfo {
                    id: m.id.clone(),
                    name: m.name.clone(),
                    enabled: m.enabled,
                    description: m.description.clone(),
                    access: m.access.clone(),
                    scope: m.scope.label_ru(),
                    runner_type: m.runner.kind_label(),
                    available,
                    status_hint,
                    source_path: item.manifest_path.to_string_lossy().to_string(),
                }
            })
            .collect()
    }

    /// Формирует JSON-схемы активных и включённых модулей для заданных областей видимости.
    pub fn schemas_for(&self, scopes: &[ToolScope]) -> Vec<serde_json::Value> {
        let Ok(guard) = self.inner.read() else {
            return Vec::new();
        };

        guard
            .modules
            .iter()
            .filter(|item| item.manifest.enabled && scopes.contains(&item.manifest.scope))
            .map(|item| {
                serde_json::json!({
                    "type": "function",
                    "function": {
                        "name": item.manifest.name,
                        "description": item.manifest.model_description,
                        "parameters": item.manifest.parameters
                    }
                })
            })
            .collect()
    }

    /// Проверяет, есть ли хотя бы один включённый модуль с указанной областью видимости.
    pub fn has_enabled_scope(&self, scope: ToolScope) -> bool {
        self.inner
            .read()
            .map(|g| {
                g.modules
                    .iter()
                    .any(|m| m.manifest.enabled && m.manifest.scope == scope)
            })
            .unwrap_or(false)
    }

    /// Проверяет, зарегистрирован ли включённый модуль с именем `name` в области `scope`.
    pub fn contains_enabled(&self, name: &str, scope: ToolScope) -> bool {
        self.inner
            .read()
            .map(|g| {
                g.modules.iter().any(|m| {
                    m.manifest.enabled && m.manifest.scope == scope && m.manifest.name == name
                })
            })
            .unwrap_or(false)
    }

    /// Возвращает имя первого включённого модуля указанной области видимости.
    pub fn first_enabled_name(&self, scope: ToolScope) -> Option<String> {
        self.inner.read().ok().and_then(|g| {
            g.modules
                .iter()
                .find(|m| m.manifest.enabled && m.manifest.scope == scope)
                .map(|m| m.manifest.name.clone())
        })
    }

    /// Исполняет модуль по имени: проверяет доступность, права, валидирует аргументы и логирует.
    pub async fn dispatch(
        &self,
        name: &str,
        raw_args: &serde_json::Value,
        ctx: &ModuleContext<'_>,
    ) -> Result<ModuleOutput, String> {
        let loaded = {
            let guard = self.inner.read().map_err(err_str)?;
            guard
                .modules
                .iter()
                .find(|m| m.manifest.name == name)
                .cloned()
        }
        .ok_or_else(|| format!("Модуль `{name}` не найден в реестре"))?;

        if !loaded.manifest.enabled {
            return Err(format!("Модуль `{name}` отключён в настройках"));
        }

        match loaded.manifest.scope {
            ToolScope::Workspace if ctx.workspace_root.is_none() => {
                return Err("Модуль рабочей папки вызван без выбранной папки".into());
            }
            ToolScope::Pcap if ctx.pcap_path.is_none() => {
                return Err("Модуль PCAP вызван без выбранного файла захвата".into());
            }
            _ => {}
        }

        let args = parse_tool_arguments(raw_args);
        ctx.logger.info(
            "MODULE",
            format!("Запуск модуля `{name}`"),
            Some(format!(
                "Аргументы: {}",
                truncate_chars(&args.to_string(), 500)
            )),
        );

        let started = Instant::now();
        let outcome = match &loaded.manifest.runner {
            RunnerConfig::SandboxFs { action } => {
                execute_sandbox_action(name, action, &args, ctx)
            }
            RunnerConfig::Cli(cli) => {
                execute_cli_module(self, &loaded, cli, &args, ctx).await
            }
        };

        let elapsed_ms = started.elapsed().as_millis();
        match outcome {
            Ok(output) => {
                let chars = output.content.chars().count();
                ctx.logger.info(
                    "MODULE",
                    format!("Модуль `{name}` выполнен за {elapsed_ms} мс ({chars} симв.)"),
                    Some(format!("Метка: {}", output.notice_label)),
                );
                Ok(output)
            }
            Err(err_msg) => {
                ctx.logger.warn(
                    "MODULE",
                    format!("Модуль `{name}` завершился с ошибкой за {elapsed_ms} мс"),
                    Some(err_msg.clone()),
                );
                Err(err_msg)
            }
        }
    }
}

/// Возвращает директории рядом с запускаемым приложением:
/// - для Linux AppImage — папку, где лежит сам `.AppImage`;
/// - для macOS `.app` — папку, в которой лежит `.app` (плюс `Contents/MacOS`);
/// - для Windows `.exe` — папку рядом с `.exe`.
fn app_host_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();

    if let Some(appimage) = std::env::var_os("APPIMAGE") {
        if let Some(parent) = Path::new(&appimage).parent() {
            dirs.push(parent.to_path_buf());
        }
    }

    if let Ok(exe_path) = std::env::current_exe() {
        if let Some(exe_dir) = exe_path.parent() {
            dirs.push(exe_dir.to_path_buf());

            // На macOS бинарник лежит внутри `SecOps Studio.app/Contents/MacOS`.
            if exe_dir.file_name().and_then(|n| n.to_str()) == Some("MacOS") {
                if let Some(app_parent) = exe_dir
                    .parent()
                    .and_then(|contents| contents.parent())
                    .and_then(|bundle| bundle.parent())
                {
                    dirs.push(app_parent.to_path_buf());
                }
            }
        }
    }

    dirs
}

/// Определяет папку модулей:
/// 1) `modules/` рядом с исполняемым файлом / `.AppImage` / `.app` (портативный режим);
/// 2) в debug-сборке `modules/` в корне исходников проекта;
/// 3) каталог данных приложения (`data_dir/modules`), при первом запуске копируя стартовые манифесты из ресурсов.
pub fn resolve_modules_dir(app: &tauri::AppHandle, data_dir: &Path) -> PathBuf {
    use tauri::Manager;

    for host_dir in app_host_dirs() {
        let portable = host_dir.join("modules");
        if portable.is_dir() {
            return portable;
        }
    }

    if cfg!(debug_assertions) {
        if let Some(repo_root) = Path::new(env!("CARGO_MANIFEST_DIR")).parent() {
            let dev_dir = repo_root.join("modules");
            if dev_dir.is_dir() {
                return dev_dir;
            }
        }
    }

    let app_modules = data_dir.join("modules");
    let needs_seed = !app_modules.exists()
        || fs::read_dir(&app_modules)
            .map(|mut entries| entries.next().is_none())
            .unwrap_or(false);

    if needs_seed {
        let _ = fs::create_dir_all(&app_modules);
        if let Ok(resource_dir) = app.path().resource_dir() {
            for candidate in [
                resource_dir.join("modules"),
                resource_dir.join("_up_").join("modules"),
            ] {
                if candidate.is_dir() {
                    let _ = copy_dir_recursive(&candidate, &app_modules);
                    break;
                }
            }
        }
    }

    app_modules
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let target = dst.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir_recursive(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

/// Сканирует подпапки `<modules_dir>/<id>/module.json` и возвращает загруженные модули и ошибки разбора.
pub fn scan_modules_dir(modules_dir: &Path) -> (Vec<LoadedModule>, Vec<String>) {
    let mut loaded = Vec::new();
    let mut errors = Vec::new();

    if !modules_dir.is_dir() {
        return (loaded, errors);
    }

    let Ok(entries) = fs::read_dir(modules_dir) else {
        errors.push(format!(
            "Не удалось прочитать папку модулей: {}",
            modules_dir.display()
        ));
        return (loaded, errors);
    };

    let mut dirs: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();

    for dir in dirs {
        let manifest_path = dir.join("module.json");
        if !manifest_path.is_file() {
            continue;
        }

        let raw = match fs::read_to_string(&manifest_path) {
            Ok(text) => text,
            Err(e) => {
                errors.push(format!("{}: {e}", manifest_path.display()));
                continue;
            }
        };

        let manifest: ModuleManifest = match serde_json::from_str(&raw) {
            Ok(m) => m,
            Err(e) => {
                errors.push(format!("{}: ошибка JSON — {e}", manifest_path.display()));
                continue;
            }
        };

        if manifest.name.trim().is_empty() {
            errors.push(format!("{}: пустое поле `name`", manifest_path.display()));
            continue;
        }

        loaded.push(LoadedModule {
            manifest,
            dir,
            manifest_path,
        });
    }

    (loaded, errors)
}

// ---------------------------------------------------------------------------
// Исполнитель sandbox_fs (безопасные операции внутри рабочей папки)
// ---------------------------------------------------------------------------

fn execute_sandbox_action(
    module_name: &str,
    action: &str,
    args: &serde_json::Value,
    ctx: &ModuleContext<'_>,
) -> Result<ModuleOutput, String> {
    let root = ctx.workspace_root.ok_or("Рабочая папка не выбрана")?;
    let rel = args["path"].as_str().unwrap_or("").trim();

    match action {
        "list_files" => {
            let content = list_directory(root, rel)?;
            let label = if rel.is_empty() { "(корень)" } else { rel };
            Ok(ModuleOutput {
                content,
                notice_label: format!("{module_name} · {label}"),
                untrusted: false,
            })
        }
        "read_file" => {
            let full = resolve(root, rel)?;
            let content = read_text(&full)?;
            Ok(ModuleOutput {
                content,
                notice_label: format!("{module_name} · {rel}"),
                untrusted: true,
            })
        }
        "search_text" => {
            let query = args["query"].as_str().unwrap_or("").trim();
            let content = search_workspace_text(root, rel, query)?;
            Ok(ModuleOutput {
                content,
                notice_label: format!("{module_name} · {query}"),
                untrusted: true,
            })
        }
        "propose_edit" => {
            let proposals = ctx
                .proposals
                .ok_or("Хранилище предложений изменений недоступно")?;
            let after = args["content"]
                .as_str()
                .ok_or_else(|| "Не указано содержимое".to_string())?;
            if after.len() > MAX_WORKSPACE_FILE_BYTES {
                return Err("Изменение превышает 128 КБ".into());
            }
            let content =
                create_edit_proposal(ctx.app, proposals, ctx.chat_id, root, rel, after)?;
            Ok(ModuleOutput {
                content,
                notice_label: format!("{module_name} · {rel}"),
                untrusted: false,
            })
        }
        "propose_create" => {
            let proposals = ctx
                .proposals
                .ok_or("Хранилище предложений изменений недоступно")?;
            let after = args["content"]
                .as_str()
                .ok_or_else(|| "Не указано содержимое нового файла".to_string())?;
            if after.len() > MAX_WORKSPACE_FILE_BYTES {
                return Err("Файл превышает 128 КБ".into());
            }
            let content =
                create_new_file_proposal(ctx.app, proposals, ctx.chat_id, root, rel, after)?;
            Ok(ModuleOutput {
                content,
                notice_label: format!("{module_name} · +{rel}"),
                untrusted: false,
            })
        }
        "propose_patch" => {
            let proposals = ctx
                .proposals
                .ok_or("Хранилище предложений изменений недоступно")?;
            let old_text = args["old_text"]
                .as_str()
                .ok_or_else(|| "Не указан заменяемый фрагмент old_text".to_string())?;
            let new_text = args["new_text"]
                .as_str()
                .ok_or_else(|| "Не указан новый фрагмент new_text".to_string())?;
            let content = create_patch_proposal(
                ctx.app,
                proposals,
                ctx.chat_id,
                root,
                rel,
                old_text,
                new_text,
            )?;
            Ok(ModuleOutput {
                content,
                notice_label: format!("{module_name} · ~{rel}"),
                untrusted: false,
            })
        }
        other => Err(format!("Неизвестное действие sandbox_fs: {other}")),
    }
}

// ---------------------------------------------------------------------------
// Исполнитель cli (внешние программы и скрипты без shell)
// ---------------------------------------------------------------------------

fn find_binary_in_dirs_or_path(name: &str, extra_dirs: &[PathBuf]) -> Option<PathBuf> {
    for dir in extra_dirs {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }

    let paths = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&paths) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn resolve_cli_executable(
    cli: &CliRunnerConfig,
    module_dir: &Path,
    custom_tshark_path: Option<&str>,
) -> Result<PathBuf, String> {
    let module_dir_str = module_dir.to_string_lossy();
    let host_dirs = app_host_dirs();

    for template in &cli.executables {
        if template.trim() == "{{tshark_path}}" {
            if let Some(custom) = custom_tshark_path.map(str::trim).filter(|s| !s.is_empty()) {
                let custom_path = Path::new(custom);
                if custom_path.is_file() {
                    return Ok(custom_path.to_path_buf());
                }
                return Err(format!("Указанный путь к TShark не найден: {custom}"));
            }
            continue;
        }

        let resolved = template.replace("{{module_dir}}", &module_dir_str);
        if resolved.contains('/') || resolved.contains('\\') {
            let p = Path::new(&resolved);
            if p.is_file() {
                return Ok(p.to_path_buf());
            }
        } else if let Some(found) = find_binary_in_dirs_or_path(&resolved, &host_dirs) {
            return Ok(found);
        }
    }

    Err(cli
        .missing_hint
        .clone()
        .unwrap_or_else(|| "Исполняемый файл модуля не найден".into()))
}

fn validate_param_value(
    name: &str,
    value: &str,
    rule: Option<&ArgRule>,
    workspace_root: Option<&Path>,
) -> Result<String, String> {
    let rule = rule.ok_or_else(|| {
        format!("Для параметра `{{{{param.{name}}}}}` не задано правило безопасности `arg_rules`")
    })?;

    if value.chars().count() > rule.max_len {
        return Err(format!(
            "Параметр `{name}` превышает лимит {} символов",
            rule.max_len
        ));
    }

    if !rule.allow_leading_dash && value.trim_start().starts_with('-') {
        return Err(format!(
            "Параметр `{name}` не может начинаться с `-` (защита от подмены флагов)"
        ));
    }

    if value.chars().any(|c| c == '\0' || c == '\r' || c == '\n') {
        return Err(format!("Параметр `{name}` содержит недопустимые символы"));
    }

    if let Some(allowed) = &rule.allowed_chars {
        if !value.chars().all(|c| allowed.contains(c)) {
            return Err(format!("Параметр `{name}` содержит запрещённые символы"));
        }
    }

    if let Some(preset) = rule.preset.as_deref() {
        match preset {
            "host_or_ip" => {
                if value.is_empty()
                    || !value
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || "._:-".contains(c))
                {
                    return Err(format!("Некорректный хост или IP в параметре `{name}`"));
                }
            }
            "port_list" => {
                if value.is_empty() || !value.chars().all(|c| c.is_ascii_digit() || c == ',' || c == '-') {
                    return Err(format!("Некорректный список портов в `{name}`"));
                }
            }
            "private_ipv4_host" => {
                let ip: std::net::Ipv4Addr = value.parse().map_err(|_| format!("Укажите IPv4-адрес в `{name}`"))?;
                if !ip.is_private() && ip != std::net::Ipv4Addr::LOCALHOST {
                    return Err(format!("В `{name}` допустим только локальный IPv4-адрес"));
                }
            }
            "private_ipv4_cidr" => {
                let (addr, prefix) = value.split_once('/').ok_or_else(|| format!("Укажите подсеть в формате IPv4/CIDR в `{name}`"))?;
                let ip: std::net::Ipv4Addr = addr.parse().map_err(|_| format!("Некорректный IPv4 в `{name}`"))?;
                let prefix: u32 = prefix.parse().map_err(|_| format!("Некорректная маска в `{name}`"))?;
                if !(24..=32).contains(&prefix) {
                    return Err("Для обнаружения устройств допустимы подсети от /24 до /32".into());
                }
                let mask = u32::MAX << (32 - prefix);
                let first = std::net::Ipv4Addr::from(u32::from(ip) & mask);
                let last = std::net::Ipv4Addr::from(u32::from(first) | !mask);
                if !((first.is_private() && last.is_private()) || (first == std::net::Ipv4Addr::LOCALHOST && prefix == 32)) {
                    return Err("Для обнаружения допустима только частная IPv4-подсеть".into());
                }
            }
            "limited_tcp_ports" => {
                let mut count = 0u32;
                for part in value.split(',') {
                    let mut bounds = part.split('-');
                    let start: u16 = bounds.next().unwrap_or("").parse().map_err(|_| format!("Некорректный порт в `{name}`"))?;
                    let end: u16 = match bounds.next() {
                        Some(raw) => raw.parse().map_err(|_| format!("Некорректный диапазон портов в `{name}`"))?,
                        None => start,
                    };
                    if start == 0 || end < start || bounds.next().is_some() {
                        return Err(format!("Некорректный диапазон портов в `{name}`"));
                    }
                    count += u32::from(end) - u32::from(start) + 1;
                    if count > 128 { return Err("За один запуск можно проверить не более 128 портов".into()); }
                }
            }
            "alnum_dash" => {
                if value.is_empty()
                    || !value
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
                {
                    return Err(format!("Параметр `{name}` допускает только буквы, цифры, `_` и `-`"));
                }
            }
            "workspace_path" => {
                let root = workspace_root.ok_or("Рабочая папка не выбрана")?;
                let resolved = resolve(root, value)?;
                return Ok(resolved.to_string_lossy().to_string());
            }
            "safe_text" => {}
            other => {
                return Err(format!("Неизвестный preset `{other}` в правиле `{name}`"));
            }
        }
    }

    Ok(value.to_string())
}

fn substitute_arg_template(
    template: &str,
    cli: &CliRunnerConfig,
    module_dir: &Path,
    model_args: &serde_json::Value,
    ctx: &ModuleContext<'_>,
) -> Result<String, String> {
    let mut result = template.replace("{{module_dir}}", &module_dir.to_string_lossy());

    if result.contains("{{pcap_path}}") {
        let pcap = ctx.pcap_path.ok_or("PCAP-файл не выбран")?;
        result = result.replace("{{pcap_path}}", &pcap.to_string_lossy());
    }

    if result.contains("{{workspace_root}}") {
        let root = ctx.workspace_root.ok_or("Рабочая папка не выбрана")?;
        result = result.replace("{{workspace_root}}", &root.to_string_lossy());
    }

    if result.contains("{{tshark_path}}") {
        let custom = ctx.tshark_path.unwrap_or("").trim();
        result = result.replace("{{tshark_path}}", custom);
    }

    while let Some(start) = result.find("{{param.") {
        let after = &result[start + "{{param.".len()..];
        let Some(end) = after.find("}}") else {
            return Err("Незакрытая подстановка {{param. в шаблоне модуля".into());
        };
        let param_name = &after[..end];
        let raw_val = match &model_args[param_name] {
            serde_json::Value::String(s) => s.clone(),
            serde_json::Value::Number(n) => n.to_string(),
            serde_json::Value::Bool(b) => b.to_string(),
            _ => return Err(format!("Модель не передала обязательный параметр `{param_name}`")),
        };

        let validated = validate_param_value(
            param_name,
            &raw_val,
            cli.arg_rules.get(param_name),
            ctx.workspace_root,
        )?;
        let placeholder = format!("{{{{param.{param_name}}}}}");
        result = result.replacen(&placeholder, &validated, 1);
    }

    Ok(result)
}

struct ConfirmGuard<'a> {
    map: &'a Mutex<HashMap<String, oneshot::Sender<bool>>>,
    id: String,
}

impl Drop for ConfirmGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.map.lock() {
            guard.remove(&self.id);
        }
    }
}

async fn request_cli_confirmation(
    module_state: &ModuleState,
    app: &tauri::AppHandle,
    module_name: &str,
    executable: &Path,
    all_args: &[String],
) -> Result<(), String> {
    let confirm_id = uuid::Uuid::new_v4().to_string();
    let (tx, rx) = oneshot::channel::<bool>();

    module_state
        .cli_confirms
        .lock()
        .map_err(err_str)?
        .insert(confirm_id.clone(), tx);

    let _guard = ConfirmGuard {
        map: &module_state.cli_confirms,
        id: confirm_id.clone(),
    };

    let preview = format!("{} {}", executable.display(), all_args.join(" "));
    let _ = app.emit(
        "cli-confirm-request",
        CliConfirmRequest {
            id: confirm_id,
            module_name: module_name.to_string(),
            executable: executable.to_string_lossy().to_string(),
            command_preview: preview,
        },
    );

    let approved = rx
        .await
        .map_err(|_| "Окно подтверждения запуска было закрыто".to_string())?;
    if !approved {
        return Err("Запуск модуля отклонён пользователем".into());
    }
    Ok(())
}

async fn run_cli_process(
    executable: &Path,
    args: &[String],
    timeout_sec: u64,
    logger: &AppLogger,
) -> Result<String, String> {
    let started = Instant::now();
    let mut command = tokio::process::Command::new(executable);
    command.args(args).kill_on_drop(true);

    // CREATE_NO_WINDOW (0x08000000): подавляет мигание консольного окна на Windows.
    #[cfg(windows)]
    {
        command.creation_flags(0x08000000);
    }

    let output = tokio::time::timeout(Duration::from_secs(timeout_sec), command.output())
        .await
        .map_err(|_| format!("Команда превысила таймаут {timeout_sec} сек."))?
        .map_err(|e| format!("Не удалось запустить {}: {e}", executable.display()))?;

    let elapsed_ms = started.elapsed().as_millis();
    let stderr = String::from_utf8_lossy(&output.stderr);

    if !output.status.success() {
        logger.error(
            "CLI",
            format!(
                "Процесс {} завершился с кодом {:?} за {elapsed_ms} мс",
                executable.display(),
                output.status.code()
            ),
            Some(truncate_chars(&stderr, 1500)),
        );
        return Err(format!("Ошибка команды: {}", truncate_chars(&stderr, 1000)));
    }

    if !stderr.trim().is_empty() {
        logger.debug(
            "CLI",
            format!("Предупреждения stderr ({elapsed_ms} мс)"),
            Some(truncate_chars(&stderr, 800)),
        );
    }

    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

async fn execute_cli_module(
    module_state: &ModuleState,
    loaded: &LoadedModule,
    cli: &CliRunnerConfig,
    model_args: &serde_json::Value,
    ctx: &ModuleContext<'_>,
) -> Result<ModuleOutput, String> {
    let executable = resolve_cli_executable(cli, &loaded.dir, ctx.tshark_path)?;

    let steps: Vec<CliStep> = if cli.steps.is_empty() {
        vec![CliStep {
            title: None,
            args: cli.args.clone(),
            optional: false,
            compact_tables: false,
            max_table_rows: None,
            max_chars: None,
        }]
    } else {
        cli.steps.clone()
    };

    let mut prepared_steps = Vec::with_capacity(steps.len());
    for step in &steps {
        let mut resolved_args = Vec::with_capacity(step.args.len());
        for tmpl in &step.args {
            resolved_args.push(substitute_arg_template(
                tmpl,
                cli,
                &loaded.dir,
                model_args,
                ctx,
            )?);
        }
        prepared_steps.push((step, resolved_args));
    }

    if cli.require_confirm {
        let preview_args: Vec<String> = prepared_steps
            .iter()
            .flat_map(|(_, a)| a.iter().cloned())
            .collect();
        request_cli_confirmation(
            module_state,
            ctx.app,
            &loaded.manifest.name,
            &executable,
            &preview_args,
        )
        .await?;
    }

    let mut blocks = Vec::new();
    let target_name = ctx
        .pcap_path
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| loaded.manifest.name.clone());

    if let Some(note) = &cli.header_note {
        blocks.push(format!("{} · {target_name}\n{note}", loaded.manifest.name));
    }

    for (step, args) in prepared_steps {
        let raw = match run_cli_process(&executable, &args, cli.timeout_sec, ctx.logger).await {
            Ok(out) => out,
            Err(err_msg) if step.optional => {
                ctx.logger.warn(
                    "CLI",
                    format!("Необязательный шаг модуля `{}` пропущен", loaded.manifest.name),
                    Some(err_msg),
                );
                continue;
            }
            Err(err_msg) => return Err(err_msg),
        };

        let mut text = if step.compact_tables {
            compact_cli_tables(&raw, step.max_table_rows.unwrap_or(DEFAULT_MAX_TABLE_ROWS))
        } else {
            raw.trim().to_string()
        };

        if let Some(limit) = step.max_chars {
            text = truncate_chars(&text, limit);
        }

        if text.is_empty() {
            continue;
        }

        if let Some(title) = &step.title {
            blocks.push(format!("[{title}]\n{text}"));
        } else {
            blocks.push(text);
        }
    }

    let mut content = blocks.join("\n\n");
    if content.trim().is_empty() {
        content = "(вывод пуст)".into();
    }
    if content.chars().count() > cli.max_output_chars {
        content = truncate_chars(&content, cli.max_output_chars);
    }

    Ok(ModuleOutput {
        content,
        notice_label: format!("{} · {target_name}", loaded.manifest.name),
        untrusted: cli.untrusted_output,
    })
}

/// Универсальное сжатие табличных отчётов CLI (разделённых строками `===...===`):
/// убирает пустые таблицы и ограничивает число строк данных до `max_rows`.
pub fn compact_cli_tables(raw: &str, max_rows: usize) -> String {
    let mut blocks: Vec<Vec<&str>> = Vec::new();
    let mut current: Vec<&str> = Vec::new();
    let mut in_block = false;

    for line in raw.lines() {
        let trimmed = line.trim();
        let is_border = trimmed.len() >= 10 && trimmed.chars().all(|c| c == '=');

        if is_border {
            if in_block {
                if !current.is_empty() {
                    blocks.push(std::mem::take(&mut current));
                }
                in_block = false;
            } else {
                in_block = true;
            }
            continue;
        }

        if in_block {
            current.push(line);
        }
    }

    if !current.is_empty() {
        blocks.push(current);
    }

    let mut sections = Vec::new();
    for block in blocks {
        let lines: Vec<&str> = block
            .into_iter()
            .filter(|l| !l.trim().is_empty())
            .collect();
        if lines.is_empty() {
            continue;
        }

        let title = lines[0].trim();
        if title.starts_with("Protocol Hierarchy") {
            let max_lines = 40;
            let mut kept: Vec<String> = lines
                .iter()
                .take(max_lines)
                .map(|s| (*s).to_string())
                .collect();
            if lines.len() > max_lines {
                kept.push(format!("... ещё {} строк(и)", lines.len() - max_lines));
            }
            sections.push(kept.join("\n"));
            continue;
        }

        let header_end = lines
            .iter()
            .rposition(|l| l.contains('|'))
            .map(|idx| idx + 1)
            .unwrap_or(1.min(lines.len()));

        let data_rows = &lines[header_end..];
        if data_rows.is_empty() {
            continue;
        }

        let mut kept: Vec<String> = lines[..header_end]
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        for row in data_rows.iter().take(max_rows) {
            kept.push((*row).to_string());
        }
        if data_rows.len() > max_rows {
            kept.push(format!(
                "... ещё {} записей (показаны первые {max_rows})",
                data_rows.len() - max_rows
            ));
        }

        sections.push(kept.join("\n"));
    }

    if sections.is_empty() {
        raw.trim().to_string()
    } else {
        sections.join("\n\n")
    }
}

// ---------------------------------------------------------------------------
// Разбор tool_calls (включая текстовый fallback для 9B-моделей)
// ---------------------------------------------------------------------------

/// Нормализует аргументы вызова: 9B-модели иногда возвращают JSON строкой или `null`.
pub fn parse_tool_arguments(raw: &serde_json::Value) -> serde_json::Value {
    if raw.is_object() {
        return raw.clone();
    }
    if let Some(text) = raw.as_str() {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return serde_json::json!({});
        }
        if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(trimmed) {
            if parsed.is_object() {
                return parsed;
            }
        }
    }
    serde_json::json!({})
}

/// Разобранный вызов модуля из ответа Ollama.
#[derive(Debug, Clone)]
pub struct ParsedToolCall {
    pub name: String,
    pub arguments: serde_json::Value,
}

/// Извлекает вызовы инструментов из сообщения Ollama (`tool_calls` или `<tool_call>`-fallback).
pub fn extract_tool_calls(message: &serde_json::Value) -> (Vec<ParsedToolCall>, bool) {
    if let Some(array) = message.get("tool_calls").and_then(|v| v.as_array()) {
        if !array.is_empty() {
            let calls = array
                .iter()
                .filter_map(|item| {
                    let func = item.get("function")?;
                    let name = func.get("name")?.as_str()?.trim().to_string();
                    let arguments = func
                        .get("arguments")
                        .cloned()
                        .unwrap_or_else(|| serde_json::json!({}));
                    Some(ParsedToolCall { name, arguments })
                })
                .collect::<Vec<_>>();
            if !calls.is_empty() {
                return (calls, false);
            }
        }
    }

    let Some(content) = message.get("content").and_then(|v| v.as_str()) else {
        return (Vec::new(), false);
    };

    let mut fallback_calls = Vec::new();
    let mut rest = content;
    while let Some(start) = rest.find("<tool_call>") {
        let after_start = &rest[start + "<tool_call>".len()..];
        let Some(end) = after_start.find("</tool_call>") else {
            break;
        };
        let raw_json = after_start[..end].trim();
        if let Some(call) = parse_call_json(raw_json) {
            fallback_calls.push(call);
        }
        rest = &after_start[end + "</tool_call>".len()..];
    }

    if !fallback_calls.is_empty() {
        return (fallback_calls, true);
    }

    let trimmed = content.trim();
    let unwrapped = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```"))
        .and_then(|s| s.strip_suffix("```"))
        .map(str::trim)
        .unwrap_or(trimmed);

    if unwrapped.starts_with('{') && unwrapped.ends_with('}') {
        if let Some(call) = parse_call_json(unwrapped) {
            return (vec![call], true);
        }
    }

    (Vec::new(), false)
}

fn parse_call_json(raw: &str) -> Option<ParsedToolCall> {
    let val: serde_json::Value = serde_json::from_str(raw).ok()?;
    let obj = val.as_object()?;

    if let Some(func) = obj.get("function").and_then(|v| v.as_object()) {
        let name = func.get("name")?.as_str()?.trim().to_string();
        let arguments = func
            .get("arguments")
            .cloned()
            .unwrap_or_else(|| serde_json::json!({}));
        return Some(ParsedToolCall { name, arguments });
    }

    let name = obj.get("name")?.as_str()?.trim().to_string();
    let has_args_key = obj.contains_key("arguments") || obj.contains_key("parameters");
    if !has_args_key {
        return None;
    }
    let arguments = obj
        .get("arguments")
        .or_else(|| obj.get("parameters"))
        .cloned()
        .unwrap_or_else(|| serde_json::json!({}));
    Some(ParsedToolCall { name, arguments })
}

// ---------------------------------------------------------------------------
// Tauri-команды управления модулями
// ---------------------------------------------------------------------------

/// Возвращает список всех модулей с проверкой доступности их внешних утилит.
#[tauri::command]
pub fn list_tools(state: State<AppState>, modules: State<ModuleState>) -> Vec<ModuleInfo> {
    let custom_tshark = state
        .db
        .lock()
        .ok()
        .and_then(|db| load_settings(&db).ok())
        .map(|s| s.tshark_path);

    modules.list_infos(custom_tshark.as_deref())
}

/// Возвращает путь к папке, откуда подгружаются модули.
#[tauri::command]
pub fn get_modules_dir(modules: State<ModuleState>) -> String {
    modules
        .inner
        .read()
        .map(|g| g.modules_dir.to_string_lossy().to_string())
        .unwrap_or_default()
}

/// Перечитывает `modules/*/module.json` с диска без перезапуска приложения.
#[tauri::command]
pub fn reload_modules(
    state: State<AppState>,
    modules: State<ModuleState>,
    logger: State<AppLogger>,
) -> Result<Vec<ModuleInfo>, String> {
    let (_count, errors) = modules.reload(&logger);
    if !errors.is_empty() {
        return Err(format!("Ошибки загрузки модулей:\n{}", errors.join("\n")));
    }
    Ok(list_tools(state, modules))
}

/// Включает или отключает модуль прямо в его файле `module.json` и обновляет реестр.
#[tauri::command]
pub fn toggle_module(
    state: State<AppState>,
    modules: State<ModuleState>,
    logger: State<AppLogger>,
    id: String,
    enabled: bool,
) -> Result<Vec<ModuleInfo>, String> {
    let manifest_path = {
        let guard = modules.inner.read().map_err(err_str)?;
        guard
            .modules
            .iter()
            .find(|m| m.manifest.id == id)
            .map(|m| m.manifest_path.clone())
            .ok_or_else(|| format!("Модуль `{id}` не найден"))?
    };

    let raw = fs::read_to_string(&manifest_path).map_err(err_str)?;
    let mut json: serde_json::Value = serde_json::from_str(&raw).map_err(err_str)?;
    json["enabled"] = serde_json::Value::Bool(enabled);

    let pretty = serde_json::to_string_pretty(&json).map_err(err_str)?;
    fs::write(&manifest_path, format!("{pretty}\n")).map_err(err_str)?;

    modules.reload(&logger);
    logger.info(
        "MODULES",
        format!(
            "Модуль `{id}` {}",
            if enabled { "включён" } else { "отключён" }
        ),
        None,
    );

    Ok(list_tools(state, modules))
}

/// Передаёт решение пользователя по запуску CLI-модуля с `require_confirm: true`.
#[tauri::command]
pub fn decide_cli_confirm(
    modules: State<ModuleState>,
    logger: State<AppLogger>,
    id: String,
    approve: bool,
) -> Result<(), String> {
    let tx = modules
        .cli_confirms
        .lock()
        .map_err(err_str)?
        .remove(&id)
        .ok_or("Запрос на подтверждение команды устарел или уже обработан")?;

    logger.info(
        "MODULES",
        format!(
            "Запуск CLI-модуля {}",
            if approve {
                "разрешён пользователем"
            } else {
                "отклонён пользователем"
            }
        ),
        None,
    );

    let _ = tx.send(approve);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_all_shipped_modules_from_disk() {
        let modules_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("modules");

        let (loaded, errors) = scan_modules_dir(&modules_dir);
        assert!(errors.is_empty(), "errors: {errors:?}");

        let names: Vec<&str> = loaded.iter().map(|m| m.manifest.name.as_str()).collect();
        for expected in [
            "list_files",
            "read_file",
            "search_text",
            "propose_edit",
            "propose_create",
            "propose_patch",
            "analyze_selected_pcap",
            "get_local_network_info",
            "nmap_discover",
            "nmap_service_scan",
        ] {
            assert!(names.contains(&expected), "missing module {expected}");
        }
    }

    #[test]
    fn limits_network_targets_and_port_ranges() {
        let rule = |preset: &str| ArgRule { preset: Some(preset.into()), allowed_chars: None, max_len: 128, allow_leading_dash: false };
        let cidr = rule("private_ipv4_cidr");
        for value in ["192.168.0.0/24", "10.0.0.2/32", "127.0.0.1/32"] { assert!(validate_param_value("subnet", value, Some(&cidr), None).is_ok(), "{value}"); }
        for value in ["0.0.0.0/0", "8.8.8.8/32", "192.168.0.0/16", "127.0.0.0/24", "192.168.0.1/99"] { assert!(validate_param_value("subnet", value, Some(&cidr), None).is_err(), "{value}"); }
        let host = rule("private_ipv4_host");
        assert!(validate_param_value("target", "192.168.0.19", Some(&host), None).is_ok());
        assert!(validate_param_value("target", "8.8.8.8", Some(&host), None).is_err());
        let ports = rule("limited_tcp_ports");
        for value in ["22,80,443", "1-128"] { assert!(validate_param_value("ports", value, Some(&ports), None).is_ok()); }
        for value in ["0", "1-129", "90-80", "65536", "80,,443", "80-90-100"] { assert!(validate_param_value("ports", value, Some(&ports), None).is_err(), "{value}"); }
    }

    #[test]
    fn validates_cli_parameters_and_blocks_flag_injection() {
        let mut rules: HashMap<String, ArgRule> = HashMap::new();
        rules.insert(
            "target".into(),
            ArgRule {
                preset: Some("host_or_ip".into()),
                allowed_chars: None,
                max_len: 128,
                allow_leading_dash: false,
            },
        );
        rules.insert(
            "ports".into(),
            ArgRule {
                preset: Some("port_list".into()),
                allowed_chars: None,
                max_len: 64,
                allow_leading_dash: false,
            },
        );

        assert!(validate_param_value("target", "192.168.0.19", rules.get("target"), None).is_ok());
        assert!(validate_param_value("target", "--script=evil", rules.get("target"), None).is_err());
        assert!(validate_param_value("target", "127.0.0.1;calc", rules.get("target"), None).is_err());
        assert!(validate_param_value("ports", "22,80-443", rules.get("ports"), None).is_ok());
        assert!(validate_param_value("ports", "80 --open", rules.get("ports"), None).is_err());
    }

    #[test]
    fn compacts_cli_tables_and_drops_empty_tables() {
        let sample = "\
================================================================================
UDP Conversations
Filter:<No Filter>
                                                           |     Total     |
                                                           | Frames  Bytes |
192.0.2.1:53000            <-> 198.51.100.2:53                 3 138 bytes
================================================================================
================================================================================
TCP Conversations
Filter:<No Filter>
                                                           |     Total     |
                                                           | Frames  Bytes |
================================================================================
===================================================================
Protocol Hierarchy Statistics
Filter:

frame                                    frames:3 bytes:138
===================================================================";

        let compacted = compact_cli_tables(sample, 15);
        assert!(compacted.contains("UDP Conversations"));
        assert!(!compacted.contains("TCP Conversations"));
        assert!(compacted.contains("Protocol Hierarchy Statistics"));
    }

    #[test]
    fn extracts_native_and_qwen_text_tool_calls() {
        let qwen_text = serde_json::json!({
            "role": "assistant",
            "content": "<tool_call>\n{\"name\": \"analyze_selected_pcap\", \"arguments\": {}}\n</tool_call>"
        });
        let (calls, fallback) = extract_tool_calls(&qwen_text);
        assert!(fallback);
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].name, "analyze_selected_pcap");
    }
}
