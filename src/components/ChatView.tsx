import { useEffect, useRef } from 'react';
import type { RefObject } from 'react';
import { ArrowUp, LoaderCircle, Plus, Square, X } from 'lucide-react';
import { PROMPT_SUGGESTIONS } from '../types';
import type { Chat, Config, Message } from '../types';
import { RichText } from './RichText';

type ChatViewProps = {
  messages: Message[];
  stream: string;
  draft: string;
  capture: string | null;
  selectedChat: Chat | undefined;
  config: Config;
  busy: boolean;
  canSeeStream: boolean;
  compact: boolean;
  agentBusy: boolean;
  agentStatus: string;
  bottomRef: RefObject<HTMLDivElement | null>;
  onDraftChange: (value: string) => void;
  onPickCapture: () => void;
  onClearCapture: () => void;
  onSend: () => void;
  onCancel: () => void;
};

/**
 * Основной экран переписки: пустое состояние с подсказками, лента сообщений
 * (включая вывод TShark, шаги модулей и решения пользователя), потоковый ответ и авто-растущий ввод.
 */
export function ChatView({
  messages,
  stream,
  draft,
  capture,
  selectedChat,
  config,
  busy,
  canSeeStream,
  compact,
  agentBusy,
  agentStatus,
  bottomRef,
  onDraftChange,
  onPickCapture,
  onClearCapture,
  onSend,
  onCancel,
}: ChatViewProps) {
  const textareaRef = useRef<HTMLTextAreaElement>(null);

  // Автоматически подстраиваем высоту поля ввода под многострочный текст (до 180px).
  useEffect(() => {
    const el = textareaRef.current;
    if (!el) return;
    el.style.height = '43px';
    const next = Math.min(el.scrollHeight, 180);
    el.style.height = `${Math.max(43, next)}px`;
  }, [draft]);

  const activeModel = selectedChat?.model || config.model;
  const activeContext = selectedChat?.context || config.context;
  const canSend = Boolean(draft.trim() || capture);
  const captureName = capture?.split(/[\\/]/).pop();

  return (
    <div className="chat-layout">
      <div className="thread">
        {messages.length === 0 && !stream && !(busy && canSeeStream) ? (
          <div className="empty">
            <h1>Чем займёмся?</h1>
            <p>Локальный помощник для анализа безопасности</p>

            <div className="suggestions">
              {PROMPT_SUGGESTIONS.map(([title, desc]) => (
                <button
                  type="button"
                  key={title}
                  onClick={() => onDraftChange(`${title}: `)}
                >
                  <strong>{title}</strong>
                  <span>{desc}</span>
                </button>
              ))}
            </div>
          </div>
        ) : (
          <div className="conversation">
            {messages.map((message, index) => {
              if (message.role === 'system') {
                return (
                  <div key={index} className="message system-note">
                    {message.content}
                  </div>
                );
              }

              const isTool = message.role === 'tool';
              const isPcapTool =
                isTool &&
                (!message.tool_name || message.tool_name === 'analyze_selected_pcap');

              const authorLabel =
                message.role === 'user'
                  ? 'Вы'
                  : isTool
                    ? isPcapTool
                      ? 'TShark · результат модуля'
                      : `Модуль · ${message.tool_name}`
                    : 'SecOps Studio';

              return (
                <div key={index} className={`message ${message.role}`}>
                  <div className="author">{authorLabel}</div>

                  <div className="message-body">
                    {isTool ? (
                      <details>
                        <summary>
                          {isPcapTool ? 'Посмотреть статистику' : 'Посмотреть вывод модуля'}
                        </summary>
                        <pre>{message.content}</pre>
                      </details>
                    ) : (
                      <RichText text={message.content} />
                    )}
                  </div>

                  {message.status === 'interrupted' && <small>Ответ прерван</small>}
                </div>
              );
            })}

            {busy && canSeeStream && (
              <div className="message assistant">
                <div className="author">
                  SecOps Studio {compact && '· сжатие контекста'}
                </div>
                <div className="message-body">
                  {stream ? (
                    <RichText text={stream} />
                  ) : (
                    <span className="waiting">
                      <LoaderCircle size={15} /> {agentStatus || 'Ожидание ответа…'}
                    </span>
                  )}
                </div>
              </div>
            )}

            <div ref={bottomRef} />
          </div>
        )}
      </div>

      <div className="composer-wrap">
        <div className="composer">
          {capture && (
            <div className="attachment">
              PCAP · разрешён анализ: {captureName}
              <button
                type="button"
                aria-label="Убрать файл"
                onClick={onClearCapture}
              >
                <X size={14} />
              </button>
            </div>
          )}

          <textarea
            ref={textareaRef}
            value={draft}
            placeholder="Спросите или опишите задачу…"
            onChange={(e) => onDraftChange(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === 'Enter' && !e.shiftKey) {
                e.preventDefault();
                onSend();
              }
            }}
          />

          <div className="composer-bottom">
            <button
              type="button"
              className="attach"
              disabled={busy}
              title="Выбрать PCAP для анализа"
              onClick={onPickCapture}
            >
              <Plus size={16} /> PCAP
            </button>

            <span className="model-name" title={activeModel}>
              {activeModel}
            </span>
            <span>·</span>
            <span>{activeContext} токенов</span>
            <span className="compact-tip">/compact — сжать контекст</span>

            {busy ? (
              <div className="composer-actions">
                {agentBusy && (
                  <span className="agent-wait">
                    {agentStatus || 'Агент выполняет задачу…'}
                  </span>
                )}
                <button
                  type="button"
                  className="send"
                  aria-label="Остановить"
                  title="Остановить выполнение"
                  onClick={onCancel}
                >
                  <Square size={15} fill="currentColor" />
                </button>
              </div>
            ) : (
              <button
                type="button"
                className="send"
                aria-label="Отправить"
                disabled={!canSend}
                onClick={onSend}
              >
                <ArrowUp size={19} />
              </button>
            )}
          </div>
        </div>

        <div className="disclaimer">Модель может ошибаться. Проверяйте важные выводы.</div>
      </div>
    </div>
  );
}
