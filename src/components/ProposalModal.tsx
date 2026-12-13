import type { Proposal } from '../types';

type ProposalModalProps = {
  proposal: Proposal;
  pendingCount: number;
  onDecide: (id: string, approve: boolean) => void;
};

/**
 * Модальное окно подтверждения файловых операций из рабочей папки:
 * полная замена (`edit`), создание нового файла (`create`) или точечный патч (`patch`).
 */
export function ProposalModal({ proposal, pendingCount, onDecide }: ProposalModalProps) {
  const isCreate = proposal.kind === 'create';
  const isPatch = proposal.kind === 'patch';

  const heading = isCreate
    ? 'Создание нового файла'
    : isPatch
      ? 'Точечная правка фрагмента'
      : 'Предложение изменения';

  return (
    <div className="modal-shade">
      <div className="review-modal">
        <h2>
          {heading}
          {pendingCount > 1 && (
            <span className="hint"> &nbsp;(ожидает: {pendingCount})</span>
          )}
        </h2>

        <p>{proposal.path}</p>
        <p className="hint">
          {isCreate
            ? 'Проверьте содержимое нового файла. Он будет создан только после подтверждения.'
            : 'Проверьте содержимое до и после. Файл будет изменён только после подтверждения.'}
        </p>

        {isCreate ? (
          <div className="review-single">
            <strong>Содержимое нового файла</strong>
            <pre>{proposal.after}</pre>
          </div>
        ) : (
          <div className="review-grid">
            <div>
              <strong>{isPatch ? 'Было (фрагмент)' : 'До'}</strong>
              <pre>{proposal.before}</pre>
            </div>
            <div>
              <strong>{isPatch ? 'Станет (фрагмент)' : 'После'}</strong>
              <pre>{proposal.after}</pre>
            </div>
          </div>
        )}

        <div className="review-actions">
          <button
            type="button"
            className="secondary"
            onClick={() => onDecide(proposal.id, false)}
          >
            Отклонить
          </button>
          <button
            type="button"
            className="primary"
            onClick={() => onDecide(proposal.id, true)}
          >
            {isCreate ? 'Создать файл' : 'Применить изменения'}
          </button>
        </div>
      </div>
    </div>
  );
}
