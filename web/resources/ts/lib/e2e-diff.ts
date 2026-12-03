import { failureOfTask, runWorker, startTask, type WorkerFactory } from './e2e-client';
import { isPublicClass } from './e2e-codes';
import { MAX_ARMOR_CHARS } from './e2e-protocol';
import { renderDiff } from './diff';
import { parseDiff, type Diff } from './diff-model';
import { failureText, nowSeconds, ProgressBox, show } from './e2e-ui';
import { linkFragment, parseFragment, rememberLink, secretItem } from './fragment';
import { t } from './i18n';
import { islandText } from './islands';
import { query } from './dom';

const DIFF_PATH = /^\/p\/[0-9A-Za-z]{12}\/diff\/(100|[1-9][0-9]?)\/(100|[1-9][0-9]?)$/;

export function diffPath(pathname: string): { readonly from: number; readonly to: number } | null {
    const match = DIFF_PATH.exec(pathname);
    if (match === null) {
        return null;
    }
    const from = Number(match[1]);
    const to = Number(match[2]);
    return from < to ? { from, to } : null;
}

export function readDiffReply(data: unknown, from: number, to: number): { kind: 'result'; value: Diff } | { kind: 'failed'; value: { type: 'failed'; error: 'unavailable'; field: null; pin: false } } | null {
    if (typeof data !== 'object' || data === null) {
        return null;
    }
    const type: unknown = Reflect.get(data, 'type');
    if (type === 'failed') {
        const error: unknown = Reflect.get(data, 'error');
        return isPublicClass(error) ? { kind: 'failed', value: { type: 'failed', error: 'unavailable', field: null, pin: false } } : null;
    }
    const json: unknown = Reflect.get(data, 'json');
    if (type !== 'diff' || typeof json !== 'string' || Object.keys(data).length !== 2) {
        return null;
    }
    const diff = parseDiff(json, from, to);
    return diff === null ? null : { kind: 'result', value: diff };
}

export interface DiffEnvironment {
    readonly e2e: WorkerFactory;
    readonly text: WorkerFactory;
}

export function bindEncryptedDiff(root: ParentNode, env: DiffEnvironment): Promise<void> | null {
    const target = query(root, '[data-diff-target]', HTMLElement);
    const a = islandText('doxland-e2e-envelope-a', MAX_ARMOR_CHARS);
    const b = islandText('doxland-e2e-envelope-b', MAX_ARMOR_CHARS);
    if (target === null || a === null || b === null) {
        return null;
    }
    const status = query(root, '[data-diff-status]', HTMLElement);
    const unlock = query(root, 'form[data-e2e-unlock]', HTMLFormElement);
    const passInput = unlock === null ? null : query(unlock, 'input[type=password]', HTMLInputElement);
    const path = diffPath(location.pathname);
    const progress = new ProgressBox(null, null, null, status);
    if (path === null) {
        show(status, 'error', t('diffFailed'));
        return null;
    }
    const textWorker = env.text;
    rememberLink(location.hash);
    const raw = parseFragment(linkFragment());
    const fragment = raw.secret.filter((item) => !item.startsWith('h2=')).join('&');
    let done: () => void = () => undefined;
    const finished = new Promise<void>((resolve) => {
        done = resolve;
    });
    if (secretItem(raw) === null) {
        show(status, 'error', t('e2eNoKey'));
        done();
        return finished;
    }
    let running = false;
    const attempt = (passphrase: string | null): void => {
        if (running) {
            return;
        }
        running = true;
        const opening = startTask(env.e2e, { type: 'open', envelopes: [a, b], revisions: [path.from - 1, path.to - 1], fragment, passphrase, now: nowSeconds(), comments: [], history: null, keep: false, vault: null }, 'opened', (message) => {
            progress.report(message);
        });
        progress.attach(opening);
        progress.update(t('diffLoading'));
        opening.result
            .then(async (result) => {
                const [older, newer] = result.documents;
                if (older === undefined || newer === undefined) {
                    throw new Error('missing revision');
                }
                if (unlock !== null) {
                    unlock.hidden = true;
                }
                const diffing = runWorker(textWorker, { type: 'diff', old: older.content, new: newer.content, from: path.from, to: path.to }, (data) => readDiffReply(data, path.from, path.to));
                progress.attach(diffing);
                progress.update(t('diffLoading'));
                const diff = await diffing.result;
                renderDiff(target, diff);
                for (const node of root.querySelectorAll<HTMLElement>('[data-e2e-title]')) {
                    node.textContent = newer.title === '' ? t('e2eUntitled') : newer.title;
                }
                status?.setAttribute('hidden', '');
            })
            .catch((error: unknown) => {
                const failure = failureOfTask(error);
                if (failure !== null && (failure.error === 'need_passphrase' || (failure.error === 'failed' && passphrase !== null)) && unlock !== null) {
                    show(status, failure.error === 'failed' ? 'error' : 'info', failure.error === 'failed' ? t('e2eFailed') : t('e2eNeedPassphrase'));
                    unlock.hidden = false;
                    passInput?.focus();
                    return;
                }
                show(status, failure === null ? 'info' : 'error', failure === null ? t('e2eCancelledOpen') : failure.error === 'unavailable' ? t('diffFailed') : failureText(failure, 'key'));
            })
            .finally(() => {
                running = false;
                progress.done();
                done();
            });
    };
    unlock?.addEventListener('submit', (event) => {
        event.preventDefault();
        if (passInput === null) {
            return;
        }
        const value = passInput.value;
        passInput.value = '';
        if (value === '') {
            passInput.focus();
            return;
        }
        attempt(value);
    });
    attempt(null);
    return finished;
}
