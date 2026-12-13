import { useEffect, useMemo, useRef, useState } from 'react';
import { Copy, Trash2, X } from 'lucide-react';
import type { LogEntry, LogLevel } from '../types';

type LogsPanelProps = {
  logs: LogEntry[];
  logFilePath: string;
  onClear: () => void;
  onClose: () => void;
};

const LEVEL_FILTERS: Array<{ value: 'all' | LogLevel; label: string }> = [
  { value: 'all', label: 'Все' },
  { value: 'error', label: 'Ошибки' },
  { value: 'warn', label: 'Предупреждения' },
  { value: 'info', label: 'Инфо' },
  { value: 'debug', label: 'Debug' },
];

function formatLocalTime(isoTimestamp: string): string {
  const date = new Date(isoTimestamp);
  if (Number.isNaN(date.getTime())) return isoTimestamp;
  return date.toLocaleTimeString('ru-RU', {
    hour12: false,
    hour: '2-digit',
    minute: '2-digit',
    second: '2-digit',
    fractionalSecondDigits: 3,
  });
}

/**
 * Нижняя диагностическая панель: в реальном времени показывает запросы к Ollama,
 * вызовы инструментов, ошибки, тайминги и причины пустых/зависших ответов.
 */
export function LogsPanel({ logs, logFilePath, onClear, onClose }: LogsPanelProps) {
  const [levelFilter, setLevelFilter] = useState<'all' | LogLevel>('all');
  const [search, setSearch] = useState('');
  const [copied, setCopied] = useState(false);
  const endRef = useRef<HTMLDivElement>(null);

  const counts = useMemo(() => {
    let error = 0;
    let warn = 0;
    for (const item of logs) {
      if (item.level === 'error') error += 1;
      else if (item.level === 'warn') warn += 1;
    }
    return { error, warn };
  }, [logs]);

  const filtered = useMemo(() => {
    const q = search.trim().toLowerCase();
    return logs.filter((entry) => {
      if (levelFilter !== 'all' && entry.level !== levelFilter) return false;
      if (!q) return true;
      return (
        entry.message.toLowerCase().includes(q) ||
        entry.category.toLowerCase().includes(q) ||
        (entry.details?.toLowerCase().includes(q) ?? false)
      );
    });
  }, [logs, levelFilter, search]);

  useEffect(() => {
    endRef.current?.scrollIntoView({ behavior: 'auto' });
  }, [filtered.length]);

  async function handleCopyAll() {
    const text = filtered
      .map((entry) => {
        const head = `[${entry.timestamp}] [${entry.level.toUpperCase()}] [${entry.category}] ${entry.message}`;
        return entry.details ? `${head}\n${entry.details}` : head;
      })
      .join('\n');

    try {
      await navigator.clipboard.writeText(text);
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
    } catch {
      // Игнорируем отказ буфера обмена в ограниченной среде.
    }
  }

  return (
    <section className="logs-panel" aria-label="Журнал диагностики">
      <div className="logs-header">
        <div className="logs-title">
          <strong>Журнал диагностики</strong>
          {logFilePath && (
            <span className="logs-path" title={logFilePath}>
              Файл: {logFilePath}
            </span>
          )}
        </div>

        <div className="logs-controls">
          <div className="logs-filters">
            {LEVEL_FILTERS.map((item) => {
              const badge =
                item.value === 'error' && counts.error > 0
                  ? ` (${counts.error})`
                  : item.value === 'warn' && counts.warn > 0
                    ? ` (${counts.warn})`
                    : '';
              return (
                <button
                  type="button"
                  key={item.value}
                  className={levelFilter === item.value ? 'active' : ''}
                  onClick={() => setLevelFilter(item.value)}
                >
                  {item.label}
                  {badge}
                </button>
              );
            })}
          </div>

          <input
            className="logs-search"
            value={search}
            onChange={(e) => setSearch(e.target.value)}
            placeholder="Поиск в журнале…"
          />

          <button type="button" className="logs-btn" onClick={() => void handleCopyAll()}>
            <Copy size={13} /> {copied ? 'Скопировано' : 'Копировать'}
          </button>

          <button type="button" className="logs-btn" onClick={onClear}>
            <Trash2 size={13} /> Очистить
          </button>

          <button type="button" className="logs-close" aria-label="Закрыть журнал" onClick={onClose}>
            <X size={15} />
          </button>
        </div>
      </div>

      <div className="logs-body">
        {filtered.length === 0 ? (
          <div className="logs-empty">Записей по текущему фильтру нет.</div>
        ) : (
          filtered.map((entry) => (
            <div key={entry.id} className={`log-row level-${entry.level}`}>
              <div className="log-line">
                <span className="log-time">{formatLocalTime(entry.timestamp)}</span>
                <span className={`log-level ${entry.level}`}>{entry.level.toUpperCase()}</span>
                <span className="log-cat">{entry.category}</span>
                <span className="log-msg">{entry.message}</span>
              </div>
              {entry.details && (
                <details className="log-details">
                  <summary>Подробности</summary>
                  <pre>{entry.details}</pre>
                </details>
              )}
            </div>
          ))
        )}
        <div ref={endRef} />
      </div>
    </section>
  );
}
