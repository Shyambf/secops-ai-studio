import { useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { open } from '@tauri-apps/plugin-dialog';
import { MoreHorizontal, PanelLeft, Terminal, X } from 'lucide-react';
import { ChatView } from './components/ChatView';
import { ConfirmModal } from './components/ConfirmModal';
import { LogsPanel } from './components/LogsPanel';
import { ProposalModal } from './components/ProposalModal';
import { SettingsView } from './components/SettingsView';
import { Sidebar } from './components/Sidebar';
import { INITIAL_CONFIG } from './types';
import type {
  Chat,
  CliConfirmRequest,
  Config,
  LogEntry,
  Message,
  Page,
  PlannedPcapCall,
  Proposal,
  StreamEvent,
  ToolInfo,
} from './types';

const MAX_UI_LOGS = 1000;

/**
 * Корневой компонент SecOps Studio: управляет чатами, настройками Ollama,
 * потоковой генерацией, PCAP-модулями, песочницей и журналом диагностики.
 */
export function App() {
  const [chats, setChats] = useState<Chat[]>([]);
  const [currentChatId, setCurrentChatId] = useState<string | null>(null);
  const [messages, setMessages] = useState<Message[]>([]);
  const [config, setConfig] = useState<Config>(INITIAL_CONFIG);
  const [draft, setDraft] = useState('');
  const [page, setPage] = useState<Page>('chat');

  const [busy, setBusy] = useState(false);
  const [activeChatId, setActiveChatId] = useState<string | null>(null);
  const [stream, setStream] = useState('');
  const [compact, setCompact] = useState(false);
  const [agentBusy, setAgentBusy] = useState(false);
  const [agentStatus, setAgentStatus] = useState('');

  const [notice, setNotice] = useState('');
  const [noticeIsError, setNoticeIsError] = useState(false);
  const [models, setModels] = useState<string[]>([]);
  const [connected, setConnected] = useState(false);
  const [checking, setChecking] = useState(false);
  const [query, setQuery] = useState('');

  const [capture, setCapture] = useState<string | null>(null);
  const [workspace, setWorkspace] = useState<string | null>(null);
  const [proposals, setProposals] = useState<Proposal[]>([]);
  const [cliConfirms, setCliConfirms] = useState<CliConfirmRequest[]>([]);
  const [deleteTarget, setDeleteTarget] = useState<Chat | null>(null);

  const [tools, setTools] = useState<ToolInfo[]>([]);
  const [modulesDir, setModulesDir] = useState('');
  const [reloadingModules, setReloadingModules] = useState(false);

  const [logs, setLogs] = useState<LogEntry[]>([]);
  const [logFilePath, setLogFilePath] = useState('');
  const [logsOpen, setLogsOpen] = useState(false);
  const [unreadErrors, setUnreadErrors] = useState(0);

  const bottomRef = useRef<HTMLDivElement>(null);
  const activeChatRef = useRef<string | null>(null);
  const viewedChatRef = useRef<string | null>(null);
  const logsOpenRef = useRef(false);

  useEffect(() => {
    logsOpenRef.current = logsOpen;
  }, [logsOpen]);

  const showInfo = (text: string) => {
    setNoticeIsError(false);
    setNotice(text);
  };

  const showError = (error: unknown) => {
    setNoticeIsError(true);
    setNotice(String(error));
  };

  async function refreshChats() {
    setChats(await invoke<Chat[]>('list_chats'));
  }

  async function selectChat(id: string) {
    viewedChatRef.current = id;
    setCurrentChatId(id);
    setPage('chat');
    setMessages(await invoke<Message[]>('get_messages', { id }));
  }

  async function createChat() {
    try {
      const id = await invoke<string>('create_chat');
      await refreshChats();
      await selectChat(id);
    } catch (error) {
      showError(error);
    }
  }

  useEffect(() => {
    let mounted = true;

    Promise.all([
      invoke<Config>('get_settings'),
      invoke<Chat[]>('list_chats'),
      invoke<string | null>('get_workspace'),
      invoke<Proposal[]>('pending_proposals'),
      invoke<LogEntry[]>('get_logs'),
      invoke<string>('get_log_file_path'),
      invoke<string>('get_modules_dir'),
    ])
      .then(([savedConfig, chatList, activeWorkspace, pending, initialLogs, path, modDir]) => {
        if (!mounted) return;
        setConfig(savedConfig);
        setChats(chatList);
        setWorkspace(activeWorkspace);
        setProposals(pending);
        setLogs(initialLogs);
        setLogFilePath(path);
        setModulesDir(modDir);

        if (chatList.length > 0) {
          void selectChat(chatList[0].id);
        }

        // Тихая автопроверка Ollama в фоне при старте приложения.
        void invoke<string[]>('list_models', { url: savedConfig.url, silent: true })
          .then((items) => {
            if (!mounted) return;
            setModels(items);
            setConnected(true);
          })
          .catch(() => {
            if (mounted) setConnected(false);
          });
      })
      .catch(showError);

    void invoke<ToolInfo[]>('list_tools').then((list) => {
      if (mounted) setTools(list);
    });

    const unlistenGeneration = listen<StreamEvent>('generation', ({ payload }) => {
      if (payload.chat_id !== activeChatRef.current) return;

      if (payload.kind === 'warning' || payload.kind === 'tool') {
        showInfo(payload.content);
      } else if (payload.kind === 'status') {
        // Очищаем промежуточный стриминговый буфер на границе нового шага агента.
        setStream('');
        setAgentStatus(payload.content);
      } else {
        setStream((prev) => prev + payload.content);
      }
    });

    const unlistenProposal = listen<Proposal>('workspace-proposal', ({ payload }) => {
      setProposals((prev) =>
        prev.some((item) => item.id === payload.id) ? prev : [...prev, payload],
      );
    });

    const unlistenCliConfirm = listen<CliConfirmRequest>('cli-confirm-request', ({ payload }) => {
      setCliConfirms((prev) =>
        prev.some((item) => item.id === payload.id) ? prev : [...prev, payload],
      );
    });

    const unlistenLog = listen<LogEntry>('app-log', ({ payload }) => {
      setLogs((prev) => {
        if (prev.some((item) => item.id === payload.id)) return prev;
        const next = [...prev, payload];
        return next.length > MAX_UI_LOGS ? next.slice(next.length - MAX_UI_LOGS) : next;
      });
      if (!logsOpenRef.current && payload.level === 'error') {
        setUnreadErrors((n) => n + 1);
      }
    });

    function handleWindowError(event: ErrorEvent) {
      void invoke('log_frontend_event', {
        level: 'error',
        category: 'UI',
        message: event.message || 'Необработанная ошибка интерфейса',
        details: event.error ? String(event.error.stack || event.error) : null,
      });
    }

    function handleUnhandledRejection(event: PromiseRejectionEvent) {
      void invoke('log_frontend_event', {
        level: 'error',
        category: 'UI',
        message: 'Необработанный сбой асинхронной операции',
        details: String(event.reason),
      });
    }

    window.addEventListener('error', handleWindowError);
    window.addEventListener('unhandledrejection', handleUnhandledRejection);

    return () => {
      mounted = false;
      window.removeEventListener('error', handleWindowError);
      window.removeEventListener('unhandledrejection', handleUnhandledRejection);
      void unlistenGeneration.then((off) => off());
      void unlistenProposal.then((off) => off());
      void unlistenCliConfirm.then((off) => off());
      void unlistenLog.then((off) => off());
    };
  }, []);

  useEffect(() => {
    bottomRef.current?.scrollIntoView({ behavior: 'smooth' });
  }, [messages, stream]);

  async function sendMessage() {
    if (busy || (!draft.trim() && !capture)) return;

    const value =
      draft.trim() ||
      (capture ? 'Проанализируй выбранный файл захвата и объясни наблюдения.' : '');
    const isCompact = value === '/compact';

    if (isCompact && capture) {
      showInfo('Сначала уберите выбранный файл или отправьте запрос на анализ.');
      return;
    }

    const hasAlwaysTools = tools.some((t) => t.enabled && t.scope === 'Локально');
    const useAgentLoop = !capture && !isCompact && (Boolean(workspace) || hasAlwaysTools);

    let chatId = currentChatId;
    let userPersisted = false;

    try {
      if (!chatId) {
        chatId = await invoke<string>('create_chat');
        await refreshChats();
        await selectChat(chatId);
      }

      setDraft('');
      setNotice('');
      setNoticeIsError(false);
      setBusy(true);
      setActiveChatId(chatId);
      activeChatRef.current = chatId;
      setCompact(isCompact);
      setStream('');
      setAgentStatus('');

      if (!isCompact) {
        setMessages((prev) => [...prev, { role: 'user', content: value, status: 'complete' }]);
      }

      if (capture) {
        showInfo('Модель выбирает PCAP-модуль…');
        const planned = await invoke<PlannedPcapCall | null>('plan_pcap', {
          id: chatId,
          goal: value,
        });
        if (!planned) {
          throw new Error(
            'Модель не запросила PCAP-модуль. Подробности ответа 9B-модели смотрите в журнале.',
          );
        }

        showInfo(`Модель запросила ${planned.name}. Выполняю анализ…`);
        const report = await invoke<string>('analyze_pcap', {
          id: chatId,
          path: capture,
          goal: value,
          toolName: planned.name,
          toolArgs: planned.arguments,
        });
        userPersisted = true;

        setMessages((prev) => [
          ...prev,
          { role: 'tool', tool_name: planned.name, content: report, status: 'complete' },
        ]);
        setCapture(null);
        showInfo('Анализ завершён, сводка отправляется модели.');

        await invoke('generate', {
          id: chatId,
          text: value,
          compact: false,
          saveUser: false,
        });
      } else if (useAgentLoop) {
        setAgentBusy(true);
        showInfo(workspace ? 'Агент изучает рабочую папку…' : 'Агент выполняет задачу…');
        await invoke('workspace_turn', { id: chatId, text: value });
        userPersisted = true;
      } else {
        await invoke('generate', {
          id: chatId,
          text: value,
          compact: isCompact,
          saveUser: true,
        });
        userPersisted = true;
      }

      setConnected(true);
      if (isCompact) {
        showInfo('Контекст сжат. История сохранена.');
      }
    } catch (error) {
      if (capture && !userPersisted) {
        setDraft(value);
      }
      showError(error);
    } finally {
      if (chatId) {
        const updated = await invoke<Message[]>('get_messages', { id: chatId }).catch(() => []);
        if (viewedChatRef.current === chatId) {
          setMessages(updated);
        }
        await refreshChats().catch(showError);
      }

      activeChatRef.current = null;
      setActiveChatId(null);
      setBusy(false);
      setStream('');
      setCompact(false);
      setAgentBusy(false);
      setAgentStatus('');
    }
  }

  async function checkConnection() {
    setChecking(true);
    setConnected(false);
    setNotice('');
    setNoticeIsError(false);
    try {
      const items = await invoke<string[]>('list_models', { url: config.url, silent: false });
      setModels(items);
      setConnected(true);
      showInfo(
        items.length > 0
          ? `Соединение установлено. Моделей: ${items.length}`
          : 'Соединение установлено, но модели не найдены.',
      );
    } catch (error) {
      showError(error);
    } finally {
      setChecking(false);
    }
  }

  async function saveSettings() {
    if (!Number.isFinite(config.context) || !Number.isFinite(config.max_tokens)) {
      showError('Проверьте модель и параметры генерации');
      return;
    }
    try {
      await invoke('save_settings', { config });
      setTools(await invoke<ToolInfo[]>('list_tools'));
      showInfo('Настройки сохранены. Новые чаты используют выбранные параметры.');
    } catch (error) {
      showError(error);
    }
  }

  async function browseTshark() {
    try {
      const file = await open({
        multiple: false,
        filters: [{ name: 'Исполняемый файл TShark', extensions: ['exe'] }],
      });
      if (typeof file === 'string') {
        setConfig((prev) => ({ ...prev, tshark_path: file }));
      }
    } catch (error) {
      showError(error);
    }
  }

  async function reloadModules() {
    setReloadingModules(true);
    try {
      const updated = await invoke<ToolInfo[]>('reload_modules');
      setTools(updated);
      showInfo(`Модули обновлены (${updated.length}).`);
    } catch (error) {
      showError(error);
      setTools(await invoke<ToolInfo[]>('list_tools').catch(() => []));
    } finally {
      setReloadingModules(false);
    }
  }

  async function toggleModule(id: string, enabled: boolean) {
    try {
      const updated = await invoke<ToolInfo[]>('toggle_module', { id, enabled });
      setTools(updated);
    } catch (error) {
      showError(error);
    }
  }

  async function renameChat(chatId: string, nextTitle: string) {
    try {
      await invoke('rename_chat', { id: chatId, title: nextTitle });
      await refreshChats();
    } catch (error) {
      showError(error);
    }
  }

  async function confirmDeleteChat(chat: Chat) {
    setDeleteTarget(null);
    try {
      await invoke('delete_chat', { id: chat.id });
      if (currentChatId === chat.id) {
        viewedChatRef.current = null;
        setCurrentChatId(null);
        setMessages([]);
      }
      await refreshChats();
    } catch (error) {
      showError(error);
    }
  }

  async function selectWorkspace() {
    if (busy) return;
    try {
      const dir = await open({ directory: true, multiple: false });
      if (typeof dir === 'string') {
        const root = await invoke<string>('set_workspace', { path: dir });
        setWorkspace(root);
        setProposals([]);
        showInfo('Рабочая папка выбрана. Прочитанный текст передаётся серверу Ollama.');
      }
    } catch (error) {
      showError(error);
    }
  }

  async function clearWorkspace() {
    if (busy) return;
    try {
      await invoke('clear_workspace');
      setWorkspace(null);
      setProposals([]);
    } catch (error) {
      showError(error);
    }
  }

  async function pickCapture() {
    try {
      const file = await open({
        multiple: false,
        filters: [{ name: 'Файлы захвата', extensions: ['pcap', 'pcapng', 'cap'] }],
      });
      if (typeof file === 'string') {
        setCapture(file);
        showInfo(
          'Файл выбран. Отправка разрешит модели запросить PCAP-модуль; сводка будет передана серверу модели.',
        );
      }
    } catch (error) {
      showError(error);
    }
  }

  async function cancelActiveGeneration() {
    if (!activeChatId) return;
    try {
      await invoke('cancel_generation', { id: activeChatId });
    } catch (error) {
      showError(error);
    }
  }

  async function decideProposal(id: string, approve: boolean) {
    try {
      const message = await invoke<string>('decide_proposal', { id, approve });
      showInfo(message);
      if (viewedChatRef.current) {
        const updated = await invoke<Message[]>('get_messages', {
          id: viewedChatRef.current,
        }).catch(() => null);
        if (updated) setMessages(updated);
      }
    } catch (error) {
      showError(error);
    } finally {
      setProposals((prev) => prev.filter((item) => item.id !== id));
    }
  }

  async function decideCliConfirm(id: string, approve: boolean) {
    try {
      await invoke('decide_cli_confirm', { id, approve });
    } catch (error) {
      showError(error);
    } finally {
      setCliConfirms((prev) => prev.filter((item) => item.id !== id));
    }
  }

  async function clearLogs() {
    try {
      await invoke('clear_logs');
      setLogs(await invoke<LogEntry[]>('get_logs'));
      setUnreadErrors(0);
    } catch (error) {
      showError(error);
    }
  }

  function toggleLogs() {
    setLogsOpen((prev) => {
      const next = !prev;
      if (next) setUnreadErrors(0);
      return next;
    });
  }

  const selectedChat = chats.find((chat) => chat.id === currentChatId);
  const canSeeStream = activeChatId === currentChatId;
  const activeProposal = proposals[0] ?? null;
  const activeCliConfirm = cliConfirms[0] ?? null;

  return (
    <div className="app">
      <Sidebar
        chats={chats}
        currentChatId={currentChatId}
        page={page}
        query={query}
        workspace={workspace}
        busy={busy}
        onQueryChange={setQuery}
        onCreateChat={() => void createChat()}
        onSelectChat={(id) => void selectChat(id)}
        onRenameChat={(chatId, nextTitle) => void renameChat(chatId, nextTitle)}
        onRequestDeleteChat={(chat) => setDeleteTarget(chat)}
        onSelectWorkspace={() => void selectWorkspace()}
        onClearWorkspace={() => void clearWorkspace()}
        onOpenSettings={() => {
          setPage('settings');
          setNotice('');
        }}
      />

      <main>
        <header>
          <div>
            <PanelLeft size={16} />
            <span>{page === 'settings' ? 'Настройки' : selectedChat?.title || 'Новый чат'}</span>
          </div>

          <div className="header-right">
            <button
              type="button"
              className={`logs-toggle ${logsOpen ? 'active' : ''}`}
              onClick={toggleLogs}
              title="Открыть журнал диагностики и ошибок"
            >
              <Terminal size={14} />
              Журнал
              {unreadErrors > 0 && <span className="err-badge">{unreadErrors}</span>}
            </button>

            <button
              type="button"
              onClick={() => {
                setPage('settings');
                setNotice('');
              }}
            >
              <span className={`dot ${connected ? 'online' : ''}`} />
              Ollama
              <MoreHorizontal size={16} />
            </button>
          </div>
        </header>

        <div className="workspace-body">
          {page === 'settings' ? (
            <SettingsView
              config={config}
              models={models}
              tools={tools}
              modulesDir={modulesDir}
              connected={connected}
              checking={checking}
              reloadingModules={reloadingModules}
              onConfigChange={setConfig}
              onConnectionReset={() => setConnected(false)}
              onCheckConnection={() => void checkConnection()}
              onBrowseTshark={() => void browseTshark()}
              onSave={() => void saveSettings()}
              onReloadModules={() => void reloadModules()}
              onToggleModule={(id, enabled) => void toggleModule(id, enabled)}
            />
          ) : (
            <ChatView
              messages={messages}
              stream={stream}
              draft={draft}
              capture={capture}
              selectedChat={selectedChat}
              config={config}
              busy={busy}
              canSeeStream={canSeeStream}
              compact={compact}
              agentBusy={agentBusy}
              agentStatus={agentStatus}
              bottomRef={bottomRef}
              onDraftChange={setDraft}
              onPickCapture={() => void pickCapture()}
              onClearCapture={() => setCapture(null)}
              onSend={() => void sendMessage()}
              onCancel={() => void cancelActiveGeneration()}
            />
          )}

          {logsOpen && (
            <LogsPanel
              logs={logs}
              logFilePath={logFilePath}
              onClear={() => void clearLogs()}
              onClose={() => setLogsOpen(false)}
            />
          )}
        </div>

        {activeProposal && (
          <ProposalModal
            proposal={activeProposal}
            pendingCount={proposals.length}
            onDecide={(id, approve) => void decideProposal(id, approve)}
          />
        )}

        {activeCliConfirm && (
          <ConfirmModal
            title={`Разрешить запуск модуля «${activeCliConfirm.module_name}»?`}
            description="Модель запросила запуск внешнего CLI-модуля. Проверьте итоговую команду:"
            details={activeCliConfirm.command_preview}
            confirmLabel="Разрешить запуск"
            cancelLabel="Отклонить"
            onConfirm={() => void decideCliConfirm(activeCliConfirm.id, true)}
            onCancel={() => void decideCliConfirm(activeCliConfirm.id, false)}
          />
        )}

        {deleteTarget && (
          <ConfirmModal
            title="Удалить чат?"
            description={`Чат «${deleteTarget.title}» и вся его история будут удалены без возможности восстановления.`}
            confirmLabel="Удалить"
            danger
            onConfirm={() => void confirmDeleteChat(deleteTarget)}
            onCancel={() => setDeleteTarget(null)}
          />
        )}

        {notice && (
          <div className={`toast ${noticeIsError ? 'toast-error' : ''}`}>
            <div className="toast-content">
              <span>{notice}</span>
              {noticeIsError && !logsOpen && (
                <button
                  type="button"
                  className="toast-log-link"
                  onClick={() => {
                    setLogsOpen(true);
                    setUnreadErrors(0);
                  }}
                >
                  Открыть журнал
                </button>
              )}
            </div>
            <button type="button" aria-label="Закрыть" onClick={() => setNotice('')}>
              <X size={15} />
            </button>
          </div>
        )}
      </main>
    </div>
  );
}
