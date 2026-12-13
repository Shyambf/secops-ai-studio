/** Метаданные чата, возвращаемые Tauri-бэкендом. */
export type Chat = {
  id: string;
  title: string;
  model: string;
  temperature: number;
  context: number;
};

/** Сообщение диалога, системная отметка или результат работы модуля. */
export type Message = {
  role: string;
  content: string;
  status: string;
  tool_name?: string;
};

/** Настройки подключения к Ollama, параметры генерации и путь к TShark. */
export type Config = {
  url: string;
  model: string;
  temperature: number;
  context: number;
  max_tokens: number;
  tshark_path: string;
};

/** Событие стриминга и статуса от Rust-бэкенда (`generation`). */
export type StreamEvent = {
  chat_id: string;
  kind: string;
  content: string;
};

/** Предложение на изменение/создание файла, требующее подтверждения пользователя. */
export type Proposal = {
  id: string;
  chat_id: string;
  kind: 'edit' | 'create' | 'patch' | string;
  path: string;
  before: string;
  after: string;
};

/** Запрос на подтверждение запуска CLI-модуля с `require_confirm: true`. */
export type CliConfirmRequest = {
  id: string;
  module_name: string;
  executable: string;
  command_preview: string;
};

/** Выбранный моделью PCAP-модуль на этапе `plan_pcap`. */
export type PlannedPcapCall = {
  name: string;
  arguments: Record<string, unknown>;
};

/** Описание подгруженного модуля из папки `modules/`. */
export type ToolInfo = {
  id: string;
  name: string;
  enabled: boolean;
  description: string;
  access: string;
  scope: string;
  runner_type: string;
  available: boolean;
  status_hint?: string | null;
  source_path: string;
};

/** Уровень записи в диагностическом журнале. */
export type LogLevel = 'debug' | 'info' | 'warn' | 'error';

/** Запись журнала событий бэкенда и фронтенда. */
export type LogEntry = {
  id: number;
  timestamp: string;
  level: LogLevel;
  category: string;
  message: string;
  details?: string | null;
};

/** Активный экран приложения. */
export type Page = 'chat' | 'settings';

/** Начальная конфигурация до загрузки сохранённых настроек из SQLite. */
export const INITIAL_CONFIG: Config = {
  url: 'http://192.168.0.19:11434',
  model: 'eriktonon/qwen3.8-uncensored:9b',
  temperature: 0.6,
  context: 4096,
  max_tokens: 1024,
  tshark_path: '',
};

/** Быстрые подсказки на пустом экране нового чата. */
export const PROMPT_SUGGESTIONS: Array<[string, string]> = [
  ['Объяснить задачу', 'Разберём сложную тему'],
  ['Проанализировать текст', 'Обсудим данные и выводы'],
  ['Продолжить разговор', 'Задайте любой вопрос'],
];
