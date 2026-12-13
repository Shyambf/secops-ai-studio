import { useEffect, useRef, useState } from 'react';
import { MoreHorizontal, Pencil, Plus, Search, Settings, Trash2 } from 'lucide-react';
import type { Chat, Page } from '../types';

type SidebarProps = {
  chats: Chat[];
  currentChatId: string | null;
  page: Page;
  query: string;
  workspace: string | null;
  busy: boolean;
  onQueryChange: (value: string) => void;
  onCreateChat: () => void;
  onSelectChat: (id: string) => void;
  onRenameChat: (chatId: string, nextTitle: string) => void;
  onRequestDeleteChat: (chat: Chat) => void;
  onSelectWorkspace: () => void;
  onClearWorkspace: () => void;
  onOpenSettings: () => void;
};

/**
 * Боковая панель навигации: создание/поиск чатов, inline-переименование,
 * контекстное меню, выбор рабочей папки и переход в настройки.
 */
export function Sidebar({
  chats,
  currentChatId,
  page,
  query,
  workspace,
  busy,
  onQueryChange,
  onCreateChat,
  onSelectChat,
  onRenameChat,
  onRequestDeleteChat,
  onSelectWorkspace,
  onClearWorkspace,
  onOpenSettings,
}: SidebarProps) {
  const [openMenuId, setOpenMenuId] = useState<string | null>(null);
  const [editingId, setEditingId] = useState<string | null>(null);
  const [editingTitle, setEditingTitle] = useState('');
  const listRef = useRef<HTMLDivElement>(null);
  const editInputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (editingId) {
      editInputRef.current?.focus();
      editInputRef.current?.select();
    }
  }, [editingId]);

  useEffect(() => {
    if (!openMenuId) return;

    function handlePointerDown(event: MouseEvent) {
      if (listRef.current && !listRef.current.contains(event.target as Node)) {
        setOpenMenuId(null);
      }
    }

    function handleKeyDown(event: KeyboardEvent) {
      if (event.key === 'Escape') {
        setOpenMenuId(null);
      }
    }

    window.addEventListener('mousedown', handlePointerDown);
    window.addEventListener('keydown', handleKeyDown);
    return () => {
      window.removeEventListener('mousedown', handlePointerDown);
      window.removeEventListener('keydown', handleKeyDown);
    };
  }, [openMenuId]);

  function commitRename(chat: Chat) {
    const trimmed = editingTitle.trim();
    setEditingId(null);
    if (trimmed && trimmed !== chat.title) {
      onRenameChat(chat.id, trimmed);
    }
  }

  const normalizedQuery = query.toLowerCase();
  const filteredChats = chats.filter((chat) =>
    chat.title.toLowerCase().includes(normalizedQuery),
  );

  return (
    <aside>
      <div className="brand">
        <span className="mark">✳</span> SecOps Studio
      </div>

      <button type="button" className="side-action" onClick={onCreateChat}>
        <Plus size={16} /> Новый чат
      </button>

      <div className="search">
        <Search size={15} />
        <input
          value={query}
          onChange={(e) => onQueryChange(e.target.value)}
          placeholder="Поиск"
        />
      </div>

      <div className="side-label">ЧАТЫ</div>

      <div className="chat-list" ref={listRef}>
        {filteredChats.map((chat) => {
          const isSelected = currentChatId === chat.id && page === 'chat';
          const isMenuOpen = openMenuId === chat.id;
          const isEditing = editingId === chat.id;

          return (
            <div key={chat.id} className={`chat-row ${isSelected ? 'selected' : ''}`}>
              {isEditing ? (
                <input
                  ref={editInputRef}
                  className="chat-rename-input"
                  value={editingTitle}
                  onChange={(e) => setEditingTitle(e.target.value)}
                  onBlur={() => commitRename(chat)}
                  onKeyDown={(e) => {
                    if (e.key === 'Enter') {
                      e.preventDefault();
                      commitRename(chat);
                    } else if (e.key === 'Escape') {
                      e.preventDefault();
                      setEditingId(null);
                    }
                  }}
                />
              ) : (
                <>
                  <button
                    type="button"
                    className="chat-name"
                    onClick={() => {
                      setOpenMenuId(null);
                      onSelectChat(chat.id);
                    }}
                  >
                    {chat.title}
                  </button>

                  <button
                    type="button"
                    className="more"
                    aria-label="Меню чата"
                    onClick={() => setOpenMenuId(isMenuOpen ? null : chat.id)}
                  >
                    <MoreHorizontal size={16} />
                  </button>
                </>
              )}

              {isMenuOpen && !isEditing && (
                <div className="context-menu">
                  <button
                    type="button"
                    onClick={() => {
                      setOpenMenuId(null);
                      setEditingId(chat.id);
                      setEditingTitle(chat.title);
                    }}
                  >
                    <Pencil size={14} /> Переименовать
                  </button>
                  <button
                    type="button"
                    onClick={() => {
                      setOpenMenuId(null);
                      onRequestDeleteChat(chat);
                    }}
                  >
                    <Trash2 size={14} /> Удалить
                  </button>
                </div>
              )}
            </div>
          );
        })}
      </div>

      <button
        type="button"
        className="settings-link workspace-link"
        disabled={busy}
        onClick={onSelectWorkspace}
      >
        ▣ &nbsp;{workspace ? 'Изменить папку' : 'Рабочая папка'}
      </button>

      {workspace && (
        <button
          type="button"
          className="workspace-name"
          title={workspace}
          disabled={busy}
          onClick={onClearWorkspace}
        >
          {workspace} &nbsp; ×
        </button>
      )}

      <button
        type="button"
        className={`settings-link ${page === 'settings' ? 'selected' : ''}`}
        onClick={onOpenSettings}
      >
        <Settings size={15} /> Настройки <span>Локально</span>
      </button>
    </aside>
  );
}
