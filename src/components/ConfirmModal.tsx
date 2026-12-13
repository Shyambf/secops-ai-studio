import type { ReactNode } from 'react';

type ConfirmModalProps = {
  title: string;
  description: string;
  details?: string;
  confirmLabel: string;
  cancelLabel?: string;
  danger?: boolean;
  onConfirm: () => void;
  onCancel: () => void;
  children?: ReactNode;
};

/**
 * Универсальное модальное окно подтверждения в стиле приложения
 * (замена системных `window.confirm` и подтверждение запуска CLI-модулей).
 */
export function ConfirmModal({
  title,
  description,
  details,
  confirmLabel,
  cancelLabel = 'Отмена',
  danger = false,
  onConfirm,
  onCancel,
}: ConfirmModalProps) {
  return (
    <div className="modal-shade">
      <div className="confirm-modal" role="dialog" aria-modal="true">
        <h2>{title}</h2>
        <p className="hint">{description}</p>

        {details && <pre className="confirm-details">{details}</pre>}

        <div className="review-actions">
          <button type="button" className="secondary" onClick={onCancel}>
            {cancelLabel}
          </button>
          <button
            type="button"
            className={danger ? 'danger-btn' : 'primary'}
            onClick={onConfirm}
          >
            {confirmLabel}
          </button>
        </div>
      </div>
    </div>
  );
}
