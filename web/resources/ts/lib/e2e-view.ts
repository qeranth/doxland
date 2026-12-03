import { tokens } from '../motion/ease';
import { flip } from '../motion/flip';
import { followers as morphFollowers, open as morphOpen } from '../motion/morph';
import { play, reducedMotion, stop } from '../motion/run';
import { bindBlockCopy } from './block-copy';
import { bindCopyButton, clipboardAvailable } from './clipboard';
import { readPrefs } from './code-prefs';
import { el, linkButton, notice, query, queryAll } from './dom';
import { cryptoAvailable, failureOfTask, startTask, type WorkerFactory } from './e2e-client';
import { MAX_ARMOR_CHARS, MAX_COMMENT_ARMOR_CHARS, MAX_COMMENTS, MAX_HISTORY, type TaskFailure, type WireComment, type WireDocument, type WireKeys } from './e2e-protocol';
import { failureText, modeOf, needsPassphraseFirst, ProgressBox, show, type E2eMode } from './e2e-ui';
import { bindKeepFragment } from './enhance';
import { forgetLink, formatFragment, keyInAddressBar, linkFragment, parseFragment, rememberLink, secretItem } from './fragment';
import { bracketed, keepLabels, t, tn } from './i18n';
import { bindScrollCues } from './scroll-cue';
import { analyzeDocument } from './intel-client';
import { displayOfHint } from './intel-hint';
import { observationsLine, renderDocument, renderFallback } from './intel-render';
import { type IntelDocument, type Kind, type View } from './intel-model';
import { islandText, readIsland } from './islands';
import type { KeyringAccess } from './keyring';
import { bindLineSelection, bindRangeScroll, splitLines } from './lines';

export type ViewState = 'idle' | 'no_key' | 'needs_passphrase' | 'working' | 'decrypted' | 'failed' | 'cancelled' | 'unavailable';

export interface OpenedSession {
    readonly keys: WireKeys;
    readonly current: string;
    readonly document: WireDocument;
    readonly mode: E2eMode;
    readonly fromKeyring: boolean;
    readonly refreshedEntry: string | null;
    readonly fragment: string;
}

export interface ViewEnvironment {
    readonly worker: WorkerFactory;
    readonly intel: WorkerFactory;
    readonly now: () => number;
    readonly fetchPinned: (pasteId: string, pin: string) => Promise<string | null>;
    readonly keepKeys: boolean;
    readonly keyring: KeyringAccess | null;
    readonly signal?: AbortSignal;
}

export interface EncryptedView {
    state(): ViewState;
    settled(): Promise<void>;
    session(): OpenedSession | null;
    onOpened(listener: (session: OpenedSession) => void): void;
    destroy(): void;
}

interface IslandComment {
    readonly id: string;
    readonly envelope: string;
}

const PASTE_PATH = /^\/p\/([0-9A-Za-z]{12})(?:\/rev\/(100|[1-9][0-9]?))?(?:\/as\/(text|code))?$/;
const LINE_LINK = /^#L([1-9][0-9]{0,6})$/;
const PROSE_KINDS: ReadonlySet<Kind> = new Set<Kind>(['text', 'mixed', 'markdown']);
const CODE_KINDS: ReadonlySet<Kind> = new Set<Kind>(['code', 'mixed']);
const DOWNLOAD_REVOKE_MS = 30_000;
const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;
const ARMOR = /^[A-Za-z0-9_-]+$/;
const PIN_ITEM = /^h2=([A-Za-z0-9_-]{43})$/;
const LOADING_DELAY_MS = 150;
const LOADING_FADE_MS = 120;

function fadeIn(node: HTMLElement, duration: number): void {
    const all = tokens();
    play(node, 'opacity', [{ opacity: 0 }, { opacity: 1 }], { duration, easing: all.fadeEase });
}

async function fadeOut(node: HTMLElement, duration: number): Promise<void> {
    const all = tokens();
    await play(node, 'opacity', [{ opacity: 1 }, { opacity: 0 }], { duration, easing: all.fadeEase, fill: 'forwards' }).finished;
    stop(node, 'opacity');
}

export interface PastePath {
    readonly id: string;
    readonly revision: number | null;
    readonly view: 'text' | 'code' | null;
}

export function pastePath(pathname: string): PastePath | null {
    const match = PASTE_PATH.exec(pathname);
    if (match === null) {
        return null;
    }
    const view = match[3] === 'text' || match[3] === 'code' ? match[3] : null;
    return { id: match[1] ?? '', revision: match[2] === undefined ? null : Number(match[2]), view };
}

export function basePath(path: PastePath): string {
    return path.revision === null ? `/p/${path.id}` : `/p/${path.id}/rev/${path.revision}`;
}

export function requestedView(container: HTMLElement, path: PastePath | null): 'text' | 'code' | null {
    const declared = container.dataset['e2eAs'];
    const fromData = declared === 'text' || declared === 'code' ? declared : null;
    return fromData ?? path?.view ?? null;
}

export function metaText(model: IntelDocument): string {
    const minutes = Math.ceil(model.stats.reading_seconds / 60);
    return PROSE_KINDS.has(model.kind) && minutes >= 2 ? tn('metaReading', minutes) : tn('lines', model.stats.lines);
}

export function offersCodeView(model: IntelDocument, display: string): boolean {
    if (model.view === 'code') {
        return false;
    }
    return display === 'text' ? model.code_lang !== 'text' : CODE_KINDS.has(model.kind);
}

export function bindLineLinks(root: HTMLElement): void {
    root.addEventListener('click', (event) => {
        const link = event.target instanceof Element ? event.target.closest('a') : null;
        const match = link === null || link.closest('td.ln') !== null ? null : LINE_LINK.exec(link.getAttribute('href') ?? '');
        if (match === null || event.button !== 0 || event.ctrlKey || event.metaKey || event.altKey || event.shiftKey) {
            return;
        }
        event.preventDefault();
        const n = Number(match[1]);
        const fragment = formatFragment({ secret: parseFragment(location.hash).secret, lines: { start: n, end: n }, hide: false });
        history.pushState(history.state, '', `${location.pathname}${fragment}`);
        dispatchEvent(new HashChangeEvent('hashchange'));
        root.ownerDocument.getElementById(`L${n}`)?.scrollIntoView({ block: 'start' });
    });
}

export function readCommentIsland(value: unknown): IslandComment[] {
    if (!Array.isArray(value) || value.length > MAX_COMMENTS) {
        return [];
    }
    const out: IslandComment[] = [];
    for (const item of value) {
        if (typeof item !== 'object' || item === null) {
            continue;
        }
        const id: unknown = Reflect.get(item, 'id');
        const envelope: unknown = Reflect.get(item, 'envelope');
        if (typeof id === 'string' && UUID.test(id) && typeof envelope === 'string' && envelope.length >= 491 && envelope.length <= MAX_COMMENT_ARMOR_CHARS && ARMOR.test(envelope)) {
            out.push({ id, envelope });
        }
    }
    return out;
}

export function readHistoryIsland(value: unknown): (string | null)[] | null {
    if (!Array.isArray(value) || value.length === 0 || value.length > MAX_HISTORY) {
        return null;
    }
    const out: (string | null)[] = [];
    for (const item of value) {
        if (item === null) {
            out.push(null);
        } else if (typeof item === 'string' && item.length <= MAX_ARMOR_CHARS && ARMOR.test(item)) {
            out.push(item);
        } else {
            return null;
        }
    }
    return out[out.length - 1] === null ? null : out;
}

export function linkFor(pathname: string, fragment: string, pin: string | null): string {
    const parsed = parseFragment(fragment);
    const secret = secretItem(parsed);
    const items = secret === null ? [] : [secret];
    if (pin !== null) {
        items.push(`h2=${pin}`);
    }
    return `${location.origin}${pathname}${formatFragment({ secret: items, lines: null, hide: false })}`;
}

function pinOf(fragment: string): string | null {
    for (const item of parseFragment(fragment).secret) {
        const match = PIN_ITEM.exec(item);
        if (match !== null) {
            return match[1] ?? null;
        }
    }
    return null;
}

function withoutPin(fragment: string): string {
    const parsed = parseFragment(fragment);
    return formatFragment({ ...parsed, secret: parsed.secret.filter((item) => !item.startsWith('h2=')), hide: false });
}

export function bindEncryptedView(env: ViewEnvironment): EncryptedView | null {
    const view = query(document, '[data-e2e-view]', HTMLElement);
    if (view === null) {
        return null;
    }
    const container = view;
    const mode = modeOf(container.dataset['e2eMode']);
    const status = query(container, '[data-e2e-status]', HTMLElement) ?? container.insertBefore(el('p', { attrs: { 'data-e2e-status': '' } }), container.firstChild);
    const progress = ProgressBox.within(container, status);
    const unlock = query(container, 'form[data-e2e-unlock]', HTMLFormElement);
    const passInput = unlock === null ? null : query(unlock, 'input[type=password]', HTMLInputElement);
    const emptySlot = (): HTMLElement => el('div', { className: 'doc', attrs: { id: 'e2e-doc', hidden: '' } });
    let slot = query(container, '#e2e-doc', HTMLElement) ?? emptySlot();
    if (!slot.isConnected) {
        (query(container, '[data-e2e-verify]', HTMLElement)?.closest('p') ?? null)?.before(slot);
        if (!slot.isConnected) {
            container.append(slot);
        }
    }
    const prefsGroups = [...new Set(queryAll(document, 'form[data-code-prefs]', HTMLFormElement).map((form) => form.closest<HTMLElement>('.code-prefs') ?? form))];
    const tools = query(container, '[data-e2e-tools]', HTMLElement);
    const meta = query(document, '[data-e2e-meta]', HTMLElement);
    const titles = queryAll(document, '[data-e2e-title]', HTMLElement);
    const placeholders = titles.map((node) => node.textContent);
    const armored = islandText('doxland-e2e-envelope', MAX_ARMOR_CHARS);
    const comments = readCommentIsland(readIsland('doxland-e2e-comments', MAX_COMMENTS * (MAX_COMMENT_ARMOR_CHARS + 128)));
    const revisionChain = readHistoryIsland(readIsland('doxland-e2e-history', MAX_HISTORY * (MAX_ARMOR_CHARS + 8)));
    const path = pastePath(location.pathname);
    const burnHint = container.dataset['e2eBurn'];
    const listeners: ((session: OpenedSession) => void)[] = [];

    let state: ViewState = 'idle';
    let pending: Promise<void> = Promise.resolve();
    let opened: OpenedSession | null = null;
    let running = false;
    let generation = 0;
    let plaintext: string | null = null;
    let downloadUrl: string | null = null;
    const copyButtons = queryAll(document, 'button[data-copy="#e2e-doc"]', HTMLButtonElement);
    const downloads = queryAll(document, 'a[data-download-local]', HTMLAnchorElement);
    const codeToggles = queryAll(document, 'a[data-e2e-code-only]', HTMLAnchorElement);

    const set = (next: ViewState, type: 'ok' | 'error' | 'info', text: string, extra: readonly Node[] = []): void => {
        state = next;
        status.hidden = false;
        show(status, type, text, extra);
    };

    const commentNodes = (): Map<string, HTMLElement> => {
        const map = new Map<string, HTMLElement>();
        for (const node of queryAll(document, '[data-e2e-comment]', HTMLElement)) {
            const id = node.dataset['e2eComment'] ?? '';
            if (UUID.test(id)) {
                map.set(id, node);
            }
        }
        return map;
    };

    const commentTexts = new Map<HTMLElement, string>();

    const renderComments = (outcomes: readonly WireComment[]): void => {
        const nodes = commentNodes();
        comments.forEach((comment, index) => {
            const node = nodes.get(comment.id);
            const outcome = outcomes[index];
            if (node === undefined || outcome === undefined) {
                return;
            }
            if (!commentTexts.has(node)) {
                commentTexts.set(node, node.textContent);
            }
            if (outcome.status === 'ok') {
                node.textContent = outcome.text;
                node.classList.remove('meta');
            } else if (outcome.status === 'duplicate') {
                const article = node.closest('article');
                if (article instanceof HTMLElement) {
                    article.hidden = true;
                }
            } else {
                node.textContent = outcome.status === 'unbound' ? t('e2eCommentUnbound') : t('e2eCommentFailed');
            }
        });
    };

    const writeMeta = (text: string | null): void => {
        if (meta !== null) {
            meta.replaceChildren(...(text === null ? [] : ['\u00b7 ', el('bdi', { text }), ' ']));
            meta.hidden = text === null;
        }
    };

    const revokeDownload = (): void => {
        if (downloadUrl !== null) {
            URL.revokeObjectURL(downloadUrl);
            downloadUrl = null;
        }
    };

    const revealActions = (shown: boolean): void => {
        for (const button of copyButtons) {
            button.hidden = !shown || !clipboardAvailable();
        }
        for (const link of downloads) {
            link.hidden = !shown;
        }
        if (!shown) {
            revokeDownload();
            for (const link of [...downloads, ...codeToggles]) {
                link.hidden = true;
            }
        }
    };

    for (const button of copyButtons) {
        bindCopyButton(
            button,
            () => (plaintext === null ? null : { text: plaintext, target: null }),
            () => t('toastCopiedText'),
        );
    }
    for (const link of downloads) {
        link.addEventListener('click', (event) => {
            event.preventDefault();
            if (plaintext === null) {
                return;
            }
            revokeDownload();
            downloadUrl = URL.createObjectURL(new Blob([plaintext], { type: 'text/plain;charset=utf-8' }));
            const save = el('a', { attrs: { download: path === null ? 'paste.txt' : `${path.id}.txt` } });
            save.href = downloadUrl;
            save.hidden = true;
            document.body.append(save);
            save.click();
            save.remove();
            const current = downloadUrl;
            setTimeout(() => {
                if (downloadUrl === current) {
                    revokeDownload();
                }
            }, DOWNLOAD_REVOKE_MS);
        });
    }

    const replaceSlot = (next: HTMLElement): void => {
        slot.replaceWith(next);
        slot = next;
    };

    const settleSlot = async (next: HTMLElement): Promise<void> => {
        const old = slot;
        const shown = old.isConnected && !old.hidden;
        const before = shown ? old.getBoundingClientRect().height : 0;
        if (shown && !reducedMotion()) {
            await fadeOut(old, 60);
        }
        const followers = morphFollowers(old.isConnected ? old : container);
        replaceSlot(next);
        fadeIn(next, 120);
        const after = next.getBoundingClientRect().height;
        if (after > before + 0.5) {
            void morphOpen(next, { from: before, followers });
        } else if (before > after + 0.5) {
            void flip(followers, () => undefined);
        }
    };

    const clearPlaintext = (): void => {
        generation += 1;
        plaintext = null;
        replaceSlot(emptySlot());
        titles.forEach((node, index) => {
            node.textContent = placeholders[index] ?? '';
        });
        if (meta !== null) {
            meta.replaceChildren();
            meta.hidden = true;
        }
        for (const [node, text] of commentTexts) {
            node.textContent = text;
            node.classList.add('meta');
            const article = node.closest('article');
            if (article instanceof HTMLElement) {
                article.hidden = false;
            }
        }
        commentTexts.clear();
        for (const node of document.querySelectorAll('[data-e2e-truncated], [data-e2e-pinned], [data-e2e-intel], [data-e2e-burn-mismatch]')) {
            node.remove();
        }
        document.querySelector('[data-e2e-observations]')?.remove();
        writeMeta(null);
        revealActions(false);
        status.hidden = false;
        opened = null;
    };

    const hideKey = (): void => {
        const lines = parseFragment(location.hash).lines;
        history.replaceState(history.state, '', `${location.pathname}${formatFragment({ secret: [], lines, hide: false })}`);
        query(container, 'button[data-e2e-hide-key]', HTMLButtonElement)?.setAttribute('hidden', '');
        query(container.ownerDocument, '.share-menu button[data-share-hide-key]', HTMLButtonElement)?.setAttribute('hidden', '');
        container.querySelector('[data-e2e-key-hidden]')?.remove();
        const note = notice('info', keepLabels(t('e2eKeyHidden')));
        note.setAttribute('data-e2e-key-hidden', '');
        tools?.after(note);
    };

    const copyLink = (pin: string | null, button: HTMLButtonElement): void => {
        bindCopyButton(
            button,
            () => {
                const target = path === null ? location.pathname : `/p/${path.id}`;
                return { text: linkFor(target, linkFragment(), pin), target: null };
            },
            () => t('shareCopied'),
        );
    };

    const renderTools = (document: WireDocument, pinned: boolean): void => {
        if (tools === null || mode === 'v1') {
            return;
        }
        tools.hidden = false;
        const copy = query(tools, 'button[data-e2e-copy-link]', HTMLButtonElement);
        const pin = pinned || (path?.revision ?? null) !== null ? document.id : null;
        if (copy !== null && clipboardAvailable()) {
            copyLink(pin, copy);
        } else {
            copy?.setAttribute('hidden', '');
        }
        if (path !== null && path.revision === null && !pinned && clipboardAvailable() && query(tools, 'button[data-e2e-copy-pinned]', HTMLButtonElement) === null) {
            const pinnedButton = el('button', { className: 'linkish', text: t('e2eCopyPinned'), attrs: { type: 'button', 'data-e2e-copy-pinned': '' } });
            copyLink(document.id, pinnedButton);
            (copy ?? tools.firstChild)?.after(pinnedButton);
        }
        const hide = query(tools, 'button[data-e2e-hide-key]', HTMLButtonElement);
        const page = container.ownerDocument;
        const shareKey = query(page, '.share-menu button[data-share-copy="key"]', HTMLButtonElement);
        if (shareKey !== null) {
            shareKey.hidden = !clipboardAvailable();
            if (!shareKey.hidden) {
                copyLink(pin, shareKey);
            }
        }
        const shareVersion = query(page, '.share-menu button[data-share-copy="version"]', HTMLButtonElement);
        if (shareVersion !== null) {
            shareVersion.hidden = !(path !== null && path.revision === null && !pinned && clipboardAvailable());
            if (!shareVersion.hidden) {
                copyLink(document.id, shareVersion);
            }
        }
        const shareHide = query(page, '.share-menu button[data-share-hide-key]', HTMLButtonElement);
        for (const button of [hide, shareHide]) {
            if (button === null) {
                continue;
            }
            button.hidden = !keyInAddressBar();
            if (button.dataset['e2eBound'] !== '1') {
                button.dataset['e2eBound'] = '1';
                button.addEventListener('click', (event) => {
                    event.preventDefault();
                    hideKey();
                });
            }
        }
        if (needsPassphraseFirst(mode) && query(tools, '[data-e2e-passphrase-share]', HTMLElement) === null) {
            tools.append(el('p', { className: 'hint', text: t('e2ePassphraseShare'), attrs: { 'data-e2e-passphrase-share': '' } }));
        }
    };

    const warnBurn = (document: WireDocument): void => {
        if (burnHint === '0' && document.burnAfterRead && meta !== null) {
            const warning = notice('error', t('e2eBurnMismatch'));
            warning.setAttribute('data-e2e-burn-mismatch', '');
            (meta.closest('p') ?? meta).after(warning);
        }
    };

    const intelNotice = (type: 'error' | 'info', text: string): void => {
        const note = notice(type, text);
        note.setAttribute('data-e2e-intel', '');
        slot.before(note);
    };

    const placeLines = (root: HTMLElement, view: View): void => {
        bindLineLinks(root);
        bindKeepFragment(root);
        bindBlockCopy(root, () => plaintext);
        const codeTable = view === 'code' ? query(root, 'table#e2e-code', HTMLTableElement) : null;
        if (codeTable !== null) {
            bindLineSelection(codeTable, env.signal === undefined ? { keepKey: true } : { keepKey: true, signal: env.signal });
        } else {
            bindRangeScroll(root, env.signal ?? null);
        }
    };

    const showDocument = (model: IntelDocument, display: string): void => {
        writeMeta(metaText(model));
        for (const link of codeToggles) {
            link.hidden = !offersCodeView(model, display);
        }
        const line = observationsLine(document, model.observations);
        if (line !== null) {
            line.setAttribute('data-e2e-observations', '');
            (meta?.closest('p') ?? status).after(line);
        }
        if (model.truncated) {
            intelNotice('info', t('viewTruncated', { shown: model.shown.lines, total: model.stats.lines }));
        }
        if (model.degraded !== null) {
            intelNotice('info', t('intelDegraded'));
        }
    };

    const renderContent = async (content: WireDocument, round: number): Promise<void> => {
        const hinted = displayOfHint(content.syntax);
        const view: View = requestedView(container, path) ?? hinted.display;
        const options = { encrypted: true, prefs: readPrefs(container), codeViewUrl: `${path === null ? location.pathname : basePath(path)}/as/code` };
        const loading = emptySlot();
        loading.hidden = false;
        loading.append(notice('info', t('intelLoading')));
        const late = setTimeout(() => {
            if (round === generation && slot.isConnected && slot.hidden) {
                replaceSlot(loading);
                fadeIn(loading, LOADING_FADE_MS);
            }
        }, LOADING_DELAY_MS);
        for (const group of prefsGroups) {
            group.hidden = view !== 'code';
        }
        const outcome = await analyzeDocument(env.intel, { text: content.content, title: content.title, syntax: view === 'code' ? (hinted.syntax ?? '') : '', view });
        clearTimeout(late);
        if (round !== generation || outcome.kind === 'cancelled') {
            return;
        }
        if (outcome.kind === 'ok') {
            await settleSlot(renderDocument(document, outcome.value, options));
            showDocument(outcome.value, hinted.display);
        } else {
            writeMeta(tn('lines', splitLines(content.content).length));
            const fallback = renderFallback(document, content.content, view, options);
            await settleSlot(fallback.root);
            intelNotice('error', t('intelFailed'));
            if (fallback.truncated) {
                intelNotice('info', t('viewTruncated', { shown: fallback.shown, total: fallback.total }));
            }
        }
        placeLines(slot, view);
    };

    const render = async (document: WireDocument, version: 1 | 2, pinned: boolean): Promise<void> => {
        const round = generation;
        plaintext = document.content;
        if (version === 2) {
            for (const node of titles) {
                node.textContent = document.title === '' ? t('e2eUntitled') : document.title;
            }
            warnBurn(document);
        }
        state = 'decrypted';
        status.replaceChildren();
        status.hidden = true;
        revealActions(true);
        if (unlock !== null) {
            unlock.hidden = true;
        }
        if (pinned) {
            const note = notice('info', t('e2ePinned', { revision: document.revision + 1 }));
            note.setAttribute('data-e2e-pinned', '');
            status.after(note);
        }
        if (version === 2) {
            renderTools(document, pinned);
        }
        if (parseFragment(location.hash).hide) {
            hideKey();
        }
        await renderContent(document, round);
    };

    const askPassphrase = (wrong: boolean): void => {
        state = 'needs_passphrase';
        set('needs_passphrase', wrong ? 'error' : 'info', wrong ? t('e2eFailed') : t('e2eNeedPassphrase'));
        if (unlock !== null) {
            unlock.hidden = false;
            passInput?.focus();
        }
    };

    const fail = (failure: TaskFailure | null, passphrase: string | null): void => {
        if (failure === null) {
            set('cancelled', 'info', t('e2eCancelledOpen'), [linkButton(t('e2eRetry'), () => start())]);
            return;
        }
        if (failure.error === 'need_passphrase') {
            askPassphrase(false);
            return;
        }
        if (failure.error === 'failed' && passphrase !== null && unlock !== null) {
            askPassphrase(true);
            return;
        }
        const keyring = env.keyring;
        if (failure.error === 'no_key' && keyring !== null && keyring.entry() !== null && secretItem(parseFragment(linkFragment())) === null) {
            set('no_key', 'info', t('keyringLocked'), [
                linkButton(bracketed(t('keyringUnlock')), () => {
                    void keyring.unlock().then((ok) => {
                        if (ok) {
                            start();
                        }
                    });
                }),
            ]);
            return;
        }
        set(failure.error === 'unavailable' ? 'unavailable' : failure.error === 'no_key' ? 'no_key' : 'failed', 'error', failureText(failure, mode));
    };

    const run = async (envelopes: readonly string[], fragment: string, passphrase: string | null, pinned: boolean): Promise<void> => {
        const task = startTask(
            env.worker,
            {
                type: 'open',
                envelopes,
                revisions: envelopes.map((_, index) => (index === 0 && path?.revision != null && !pinned ? path.revision - 1 : null)),
                fragment,
                passphrase,
                now: env.now(),
                comments: pinned || path?.revision != null ? [] : comments.map((comment) => comment.envelope),
                history: pinned ? null : revisionChain,
                keep: env.keepKeys && path?.revision == null,
                vault: fragment === '' ? (env.keyring?.entry() ?? null) : null,
            },
            'opened',
            (message) => {
                progress.report(message);
            },
        );
        progress.attach(task);
        try {
            const result = await task.result;
            const [document] = result.documents;
            if (document === undefined) {
                throw new Error('no document');
            }
            const rendering = render(document, result.version, pinned);
            if (result.version === 2 && !pinned && path?.revision == null) {
                renderComments(result.comments);
            }
            const fromKeyring = fragment === '' && env.keyring?.entry() != null;
            if (result.version === 2 && result.keys !== null && !pinned && path?.revision == null) {
                opened = { keys: result.keys, current: envelopes[0] ?? '', document, mode, fromKeyring, refreshedEntry: result.entry, fragment };
            } else if (result.version === 2 && result.keys !== null && pinned) {
                const current = result.documents[1];
                if (current !== undefined) {
                    opened = { keys: result.keys, current: envelopes[1] ?? '', document: current, mode, fromKeyring, refreshedEntry: null, fragment };
                }
            }
            if (opened !== null) {
                for (const listener of listeners) {
                    listener(opened);
                }
            }
            await rendering;
            bindScrollCues(container);
        } catch (error) {
            const failure = failureOfTask(error);
            if (failure?.pin === true && !pinned && path !== null && armored !== null) {
                const pin = pinOf(fragment);
                const fetched = pin === null ? null : await env.fetchPinned(path.id, pin);
                if (fetched !== null) {
                    progress.done();
                    await run([fetched, armored], fragment, passphrase, true);
                    return;
                }
            }
            fail(failure, passphrase);
        } finally {
            progress.done();
        }
    };

    const open = (passphrase: string | null): void => {
        if (running || armored === null) {
            return;
        }
        const raw = linkFragment();
        const fragment = path?.revision != null ? withoutPin(raw) : raw;
        if (secretItem(parseFragment(fragment)) === null) {
            const hasItems = /(?:^|[#&])(?:k|k2|p2|h2)(?:=|&|$)/.test(raw);
            if (!hasItems && path?.revision == null && (env.keyring?.entry() ?? null) !== null) {
                running = true;
                set('working', 'info', t('viewDecrypting'));
                pending = run([armored], '', null, false).finally(() => {
                    running = false;
                });
                return;
            }
            set(hasItems ? 'failed' : 'no_key', 'error', hasItems ? t('e2eBadLink') : mode === 'passphrase' ? t('e2eNoAnchor') : t('e2eNoKey'));
            return;
        }
        if (needsPassphraseFirst(mode) && passphrase === null) {
            askPassphrase(false);
            return;
        }
        running = true;
        set('working', 'info', t('viewDecrypting'));
        pending = run([armored], fragment, passphrase, false).finally(() => {
            running = false;
        });
    };

    const start = (): void => {
        rememberLink(location.hash);
        open(null);
    };

    if (armored === null) {
        set('failed', 'error', t('e2eFailed'));
        return { state: () => state, settled: () => pending, session: () => null, onOpened: () => undefined, destroy: () => undefined };
    }
    if (!cryptoAvailable()) {
        set('unavailable', 'error', t('e2eUnavailable'));
        return { state: () => state, settled: () => pending, session: () => null, onOpened: () => undefined, destroy: () => undefined };
    }
    const scoped = env.signal === undefined ? {} : { signal: env.signal };
    const leave = (): void => {
        clearPlaintext();
        listeners.length = 0;
        if (!keyInAddressBar()) {
            forgetLink();
        }
        state = 'idle';
    };

    unlock?.addEventListener('submit', (event) => {
        event.preventDefault();
        if (running || state === 'decrypted' || passInput === null) {
            return;
        }
        const passphrase = passInput.value;
        passInput.value = '';
        if (passphrase === '') {
            passInput.focus();
            return;
        }
        open(passphrase);
    });

    addEventListener(
        'hashchange',
        () => {
            if (keyInAddressBar()) {
                rememberLink(location.hash);
            }
            if (state === 'no_key' || state === 'failed') {
                open(null);
            }
        },
        scoped,
    );

    addEventListener('pagehide', leave, scoped);

    addEventListener(
        'pageshow',
        (event) => {
            if (event.persisted && state === 'idle') {
                start();
            }
        },
        scoped,
    );

    start();
    return {
        state: () => state,
        settled: () => pending,
        session: () => opened,
        onOpened: (listener) => {
            listeners.push(listener);
            if (opened !== null) {
                listener(opened);
            }
        },
        destroy: leave,
    };
}
