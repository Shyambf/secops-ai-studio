import { CheckCircle2, ChevronDown, FolderOpen, RefreshCw } from 'lucide-react';
import type { Config, ToolInfo } from '../types';

type SettingsViewProps = {
  config: Config;
  models: string[];
  tools: ToolInfo[];
  modulesDir: string;
  connected: boolean;
  checking: boolean;
  reloadingModules: boolean;
  onConfigChange: (next: Config) => void;
  onConnectionReset: () => void;
  onCheckConnection: () => void;
  onBrowseTshark: () => void;
  onSave: () => void;
  onReloadModules: () => void;
  onToggleModule: (id: string, enabled: boolean) => void;
};

/**
 * Экран настроек подключения к Ollama, параметров генерации, пути к TShark
 * и управления подгружаемыми модулями из папки `modules/`.
 */
export function SettingsView({
  config,
  models,
  tools,
  modulesDir,
  connected,
  checking,
  reloadingModules,
  onConfigChange,
  onConnectionReset,
  onCheckConnection,
  onBrowseTshark,
  onSave,
  onReloadModules,
  onToggleModule,
}: SettingsViewProps) {
  function handleNumericChange(field: 'context' | 'max_tokens', raw: string) {
    const nextValue = raw === '' ? Number.NaN : Number(raw);
    onConfigChange({ ...config, [field]: nextValue });
  }

  return (
    <section className="settings-page">
      <h1>Настройки</h1>
      <p className="sub">Модель, подключение и подгружаемые модули</p>

      <div className="divider" />

      <h2>Подключение Ollama</h2>
      <p className="hint">Локальный сервер или компьютер в сети</p>

      <label>
        Адрес сервера
        <input
          value={config.url}
          onChange={(e) => {
            onConfigChange({ ...config, url: e.target.value });
            onConnectionReset();
          }}
          placeholder="http://127.0.0.1:11434"
        />
      </label>

      <label>
        Модель
        <div className="model-input">
          <input
            list="models"
            value={config.model}
            onChange={(e) => onConfigChange({ ...config, model: e.target.value })}
          />
          <ChevronDown size={16} />
          <datalist id="models">
            {models.map((model) => (
              <option key={model} value={model} />
            ))}
          </datalist>
        </div>
      </label>

      <label>
        Путь к TShark (необязательно)
        <div className="path-input-row">
          <input
            value={config.tshark_path}
            onChange={(e) => onConfigChange({ ...config, tshark_path: e.target.value })}
            placeholder="Автопоиск (C:\Program Files\Wireshark\tshark.exe или PATH)"
          />
          <button
            type="button"
            className="secondary browse-btn"
            onClick={onBrowseTshark}
            title="Выбрать tshark.exe"
          >
            <FolderOpen size={14} /> Обзор…
          </button>
        </div>
      </label>

      <h2 className="generation-title">Параметры генерации</h2>

      <div className="range-label">
        <span>Температура</span>
        <span>{config.temperature.toFixed(1)}</span>
      </div>

      <input
        className="slider"
        type="range"
        min="0"
        max="2"
        step="0.1"
        value={config.temperature}
        onChange={(e) => onConfigChange({ ...config, temperature: Number(e.target.value) })}
      />
      <p className="hint range-hint">
        Меньше — точнее&nbsp;&nbsp; · &nbsp;&nbsp;Больше — разнообразнее
      </p>

      <div className="setting-grid">
        <label>
          Контекст
          <input
            type="number"
            min="512"
            max="131072"
            step="512"
            value={Number.isFinite(config.context) ? config.context : ''}
            onChange={(e) => handleNumericChange('context', e.target.value)}
          />
        </label>

        <label>
          Максимум ответа
          <input
            type="number"
            min="1"
            max="32768"
            value={Number.isFinite(config.max_tokens) ? config.max_tokens : ''}
            onChange={(e) => handleNumericChange('max_tokens', e.target.value)}
          />
        </label>
      </div>

      <div className="settings-buttons">
        <button
          type="button"
          className="primary"
          disabled={checking}
          onClick={onCheckConnection}
        >
          {checking ? 'Проверка…' : 'Проверить связь'}
        </button>

        <button type="button" className="secondary" onClick={onSave}>
          Сохранить
        </button>

        {connected && (
          <span className="success">
            <CheckCircle2 size={15} /> Соединение установлено
          </span>
        )}
      </div>

      <p className="hint">Изменения модели и её параметров применяются к новым чатам.</p>

      <div className="divider" />

      <div className="modules-header">
        <div>
          <h2>Модули и инструменты</h2>
          <p className="hint modules-dir" title={modulesDir}>
            Папка модулей: {modulesDir || '…'}
          </p>
        </div>

        <button
          type="button"
          className="secondary reload-modules-btn"
          disabled={reloadingModules}
          onClick={onReloadModules}
        >
          <RefreshCw size={14} className={reloadingModules ? 'spin-icon' : ''} />
          {reloadingModules ? 'Обновление…' : 'Перезагрузить модули'}
        </button>
      </div>

      {tools.map((tool) => (
        <div
          className={`tool-row ${!tool.enabled ? 'tool-disabled' : ''}`}
          key={tool.id}
        >
          <div className="tool-main">
            <label className="tool-toggle">
              <input
                type="checkbox"
                checked={tool.enabled}
                onChange={(e) => onToggleModule(tool.id, e.target.checked)}
              />
              <strong>{tool.name}</strong>
            </label>
            <div className="tool-desc">{tool.description}</div>
            {tool.status_hint && (
              <div className={tool.available ? 'tool-ok' : 'tool-missing'}>
                {tool.status_hint}
              </div>
            )}
          </div>
          <small>
            {tool.scope} · {tool.access} · {tool.runner_type}
          </small>
        </div>
      ))}
    </section>
  );
}
