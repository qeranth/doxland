import { el, query } from './dom';
import { cryptoAvailable, failureOfTask, startTask, type WorkerFactory } from './e2e-client';
import { MAX_ARMOR_CHARS, MAX_COMMENT_ARMOR_CHARS, MAX_REVIEW_TOKEN_CHARS } from './e2e-protocol';
import { failureText, show } from './e2e-ui';
import { islandText } from './islands';
import { t } from './i18n';
import { fillCodeTable, splitLines } from './lines';

export function bindModeratorReview(root: ParentNode, worker: WorkerFactory): Promise<void> | null {
    const container = query(root, '[data-e2e-review]', HTMLElement);
    const token = islandText('doxland-review-token', MAX_REVIEW_TOKEN_CHARS);
    const envelope = islandText('doxland-review-envelope', MAX_ARMOR_CHARS);
    const comment = islandText('doxland-review-comment', MAX_COMMENT_ARMOR_CHARS);
    if (container === null || token === null || (envelope === null) === (comment === null)) {
        return null;
    }
    const status = query(container, '[data-e2e-review-status]', HTMLElement);
    const button = query(container, 'button[data-e2e-review-open]', HTMLButtonElement);
    const title = query(container, '[data-e2e-review-title]', HTMLElement);
    const meta = query(container, '[data-e2e-review-meta]', HTMLElement);
    const table = query(container, 'table.paste-code', HTMLTableElement);
    const body = query(container, '[data-e2e-review-comment]', HTMLElement);
    if (!cryptoAvailable()) {
        show(status, 'error', t('e2eUnavailable'));
        return null;
    }
    let finish: () => void = () => undefined;
    const settled = new Promise<void>((resolve) => {
        finish = resolve;
    });
    const open = (): void => {
        if (button !== null) {
            button.disabled = true;
        }
        show(status, 'info', t('reviewOpening'));
        const task = startTask(worker, { type: 'review_open', token, envelope, comment }, 'reviewed');
        task.result
            .then((result) => {
                if (result.document !== null) {
                    if (title !== null) {
                        title.textContent = result.document.title === '' ? t('e2eUntitled') : result.document.title;
                    }
                    if (meta !== null) {
                        meta.textContent = t('e2eMetaSyntax', { syntax: result.document.syntax });
                        meta.hidden = false;
                    }
                    if (table !== null) {
                        const rendered = fillCodeTable(table, splitLines(result.document.content));
                        table.hidden = false;
                        if (rendered.truncated) {
                            table.before(el('p', { className: 'notice notice-info', text: `[*] ${t('viewTruncated', { shown: rendered.shown, total: rendered.total })}` }));
                        }
                    }
                } else if (body !== null) {
                    body.textContent = result.comment ?? '';
                    body.hidden = false;
                }
                button?.remove();
                show(status, 'ok', t('reviewOpened'));
            })
            .catch((error: unknown) => {
                const failure = failureOfTask(error);
                if (button !== null) {
                    button.disabled = false;
                }
                show(status, 'error', failure === null ? t('e2eCancelledOpen') : failure.error === 'bad_link' ? t('reviewFailed') : failureText(failure, 'key'));
            })
            .finally(finish);
    };
    addEventListener('pagehide', () => {
        table?.replaceChildren(el('tbody'));
        if (body !== null) {
            body.textContent = '';
            body.hidden = true;
        }
    });
    if (button === null) {
        open();
    } else {
        button.hidden = false;
        button.addEventListener('click', (event) => {
            event.preventDefault();
            open();
        });
    }
    return settled;
}
