import { FONT_KEYS, renderBanner } from './banner-fonts';
import { problemText } from './banner-tool';
import { el } from './dom';
import { isHidden, runHidden } from './eggs';
import { TITLE_KEY } from './handover';
import { getJson, postForm, type Fetcher } from './http';
import { bracketed, t, type MessageKey } from './i18n';
import { csrfToken, FREE_THEMES, isTheme, USERNAME, type Me } from './islands';
import { metaLine, parsePeek, PASTE_ID } from './peek';
import { currentTheme, shortcutsOn, switchShortcuts, switchTheme, usableThemes } from './prefs';
import { exactText, fullDateText, parseWhen, relativeText } from './when';

export const COMMANDS = ['help', 'new', 'next', 'random', 'open', 'search', 'browse', 'ls', 'cat', 'whoami', 'inbox', 'theme', 'lang', 'keys', 'banner', 'history', 'date', 'clear', 'exit'] as const;
export type Command = (typeof COMMANDS)[number];

export const LOCALES = ['ar', 'bn', 'cs', 'de', 'en', 'es', 'fa', 'fil', 'fr', 'hi', 'id', 'it', 'ja', 'ko', 'ms', 'nl', 'pl', 'pt-BR', 'ro', 'ru', 'sw', 'th', 'tr', 'uk', 'ur', 'vi', 'zh-CN'] as const;

export const HISTORY_KEY = 'doxland:term:v1';
const MAX_INPUT_CHARS = 200;
const MAX_HISTORY = 50;
const MAX_SCROLLBACK = 500;
const MAX_TITLE_CHARS = 120;
const FETCH_TIMEOUT_MS = 5000;
const MAX_REPLY_BYTES = 16_384;
const SECRET = /#|k2=|password|token/i;
const SEARCH_STRIP = /[\p{Cc}؜‎‏‪-‮⁦-⁩]/gu;
const BROWSE: Readonly<Record<string, string>> = { newest: '/browse', trending: '/trending', best: '/best', following: '/following' };
const HELP: Readonly<Record<Command, MessageKey>> = {
    help: 'termHelpHelp',
    new: 'termHelpNew',
    next: 'termHelpNext',
    random: 'termHelpRandom',
    open: 'termHelpOpen',
    search: 'termHelpSearch',
    browse: 'termHelpBrowse',
    ls: 'termHelpLs',
    cat: 'termHelpCat',
    whoami: 'termHelpWhoami',
    inbox: 'termHelpInbox',
    theme: 'termHelpTheme',
    lang: 'termHelpLang',
    keys: 'termHelpKeys',
    banner: 'termHelpBanner',
    history: 'termHelpHistory',
    date: 'termHelpDate',
    clear: 'termHelpClear',
    exit: 'termHelpExit',
};
export interface ParsedLine {
    readonly command: string;
    readonly args: readonly string[];
}

export interface TerminalHost {
    readonly doc: Document;
    readonly me: Me | null;
    readonly fetcher: Fetcher;
    readonly navigate: (path: string) => void;
    readonly reload: () => void;
    readonly random: () => number;
}

export function parseLine(input: string): ParsedLine | null {
    const words = input.trim().slice(0, MAX_INPUT_CHARS).split(/ +/).filter((word) => word !== '');
    const [first, ...args] = words;
    if (first === undefined) {
        return null;
    }
    return { command: first.replace(/[A-Z]/g, (char) => char.toLowerCase()), args };
}

export function isCommand(value: string): value is Command {
    return (COMMANDS as readonly string[]).includes(value);
}

export function storable(line: string): boolean {
    const parsed = parseLine(line);
    return parsed !== null && !SECRET.test(parsed.args.join(' '));
}

function session(): Storage | null {
    try {
        return typeof sessionStorage === 'object' ? sessionStorage : null;
    } catch {
        return null;
    }
}

export function loadHistory(): string[] {
    try {
        const raw = session()?.getItem(HISTORY_KEY) ?? null;
        const value: unknown = raw === null ? [] : JSON.parse(raw);
        return Array.isArray(value) ? value.filter((item): item is string => typeof item === 'string' && item.length <= MAX_INPUT_CHARS && storable(item)).slice(-MAX_HISTORY) : [];
    } catch {
        return [];
    }
}

function rememberTitle(title: string): void {
    try {
        if (title === '') {
            session()?.removeItem(TITLE_KEY);
        } else {
            session()?.setItem(TITLE_KEY, title);
        }
    } catch {
        return;
    }
}

function saveHistory(items: readonly string[]): void {
    try {
        session()?.setItem(HISTORY_KEY, JSON.stringify(items.slice(-MAX_HISTORY)));
    } catch {
        return;
    }
}

export function rawUrlEncode(text: string): string {
    return encodeURIComponent(text).replace(/[!'()*]/g, (char) => `%${char.charCodeAt(0).toString(16).toUpperCase()}`);
}

export function searchPath(words: readonly string[]): string | null {
    const query = words
        .join(' ')
        .replace(SEARCH_STRIP, '')
        .replace(/[/\\]/g, ' ')
        .replace(/\s+/gu, ' ')
        .trim();
    const length = [...query].length;
    if (length < 2 || length > 100 || query === '.' || query === '..') {
        return null;
    }
    return `/search/${rawUrlEncode(query)}`;
}

export function openTarget(arg: string, origin: string): string | null {
    if (PASTE_ID.test(arg)) {
        return `/p/${arg}`;
    }
    if (!/^(?:https?:\/\/|\/(?![/\\]))/i.test(arg)) {
        return null;
    }
    let url: URL;
    try {
        url = new URL(arg, origin);
    } catch {
        return null;
    }
    if (url.origin !== origin || (url.protocol !== 'https:' && url.protocol !== 'http:') || url.username !== '' || url.password !== '' || url.search !== '') {
        return null;
    }
    return `${url.pathname}${url.hash}`;
}

export function nextPath(pathname: string): string {
    const match = /^\/p\/([0-9A-Za-z]{12})(?:\/|$)/.exec(pathname);
    return match === null ? '/random' : `/p/${match[1] ?? ''}/next`;
}

function localeName(code: string): string {
    try {
        return new Intl.DisplayNames([code], { type: 'language' }).of(code) ?? code;
    } catch {
        return code;
    }
}

interface RecentItem {
    readonly id: string;
    readonly title: string;
    readonly author: string | null;
    readonly at: Date;
}

export function parseRecent(body: unknown): RecentItem[] | null {
    const items: unknown = typeof body === 'object' && body !== null ? Reflect.get(body, 'items') : null;
    if (!Array.isArray(items) || items.length > 10) {
        return null;
    }
    const out: RecentItem[] = [];
    for (const item of items) {
        if (typeof item !== 'object' || item === null) {
            return null;
        }
        const id: unknown = Reflect.get(item, 'id');
        const title: unknown = Reflect.get(item, 'title');
        const author: unknown = Reflect.get(item, 'author');
        const atRaw: unknown = Reflect.get(item, 'at');
        const at = typeof atRaw === 'string' ? parseWhen(atRaw) : null;
        if (typeof id !== 'string' || !PASTE_ID.test(id) || typeof title !== 'string' || title.length > 400 || (author !== null && (typeof author !== 'string' || !USERNAME.test(author))) || at === null) {
            return null;
        }
        out.push({ id, title, author, at });
    }
    return out;
}

function clip(text: string, max: number): string {
    const chars = [...text];
    return chars.length <= max ? text.padEnd(max - (chars.length - text.length)) : `${chars.slice(0, max - 1).join('')}…`;
}

export class Terminal {
    private readonly dialog: HTMLDialogElement;
    private readonly log: HTMLElement;
    private readonly input: HTMLInputElement;
    private history: string[];
    private cursor: number;
    private opener: Element | null = null;

    constructor(private readonly host: TerminalHost) {
        const doc = host.doc;
        this.history = loadHistory();
        this.cursor = this.history.length;
        this.log = el('div', { className: 'term-log', attrs: { role: 'log', 'aria-live': 'polite' } });
        this.input = el('input', {
            className: 'term-input',
            attrs: { id: 'term-input', type: 'text', maxlength: String(MAX_INPUT_CHARS), autocomplete: 'off', autocapitalize: 'off', autocorrect: 'off', spellcheck: 'false', dir: 'ltr', enterkeyhint: 'go' },
        });
        const form = el('form', { className: 'term-line', attrs: { method: 'dialog' } }, [el('label', { className: 'term-prompt', text: '>', attrs: { for: 'term-input', 'aria-label': t('termInputLabel') } }), this.input]);
        const close = el('button', { className: 'linkish term-close', text: bracketed(t('termClose')), attrs: { type: 'button' } });
        this.dialog = el('dialog', { className: 'term', attrs: { 'aria-label': t('termTitle') } }, [el('p', { className: 'term-title', text: t('termTitle') }), this.log, form, close]);
        close.addEventListener('click', () => {
            this.close();
        });
        form.addEventListener('submit', (event) => {
            event.preventDefault();
            const line = this.input.value;
            this.input.value = '';
            void this.run(line);
        });
        this.input.addEventListener('keydown', (event) => {
            this.key(event);
        });
        this.dialog.addEventListener('close', () => {
            const opener = this.opener;
            this.opener = null;
            if (opener instanceof HTMLElement && opener.isConnected) {
                opener.focus();
            }
        });
        doc.body.append(this.dialog);
    }

    get attached(): boolean {
        return this.dialog.isConnected;
    }

    show(): void {
        if (this.dialog.open) {
            this.input.focus();
            return;
        }
        this.opener = this.host.doc.activeElement;
        this.dialog.showModal();
        this.input.focus();
    }

    close(): void {
        if (this.dialog.open) {
            this.dialog.close();
        }
    }

    print(...lines: readonly string[]): void {
        for (const line of lines) {
            this.log.append(el('div', { className: 'term-out', text: line }));
        }
        while (this.log.childElementCount > MAX_SCROLLBACK) {
            this.log.firstElementChild?.remove();
        }
        this.log.scrollTop = this.log.scrollHeight;
    }

    private go(path: string): void {
        this.close();
        this.host.navigate(path);
    }

    private key(event: KeyboardEvent): void {
        if (event.isComposing) {
            return;
        }
        if (event.key === 'ArrowUp' || event.key === 'ArrowDown') {
            event.preventDefault();
            const step = event.key === 'ArrowUp' ? -1 : 1;
            this.cursor = Math.max(0, Math.min(this.history.length, this.cursor + step));
            this.input.value = this.history[this.cursor] ?? '';
            return;
        }
        if (event.key === 'Tab' && !event.shiftKey) {
            const text = this.input.value;
            if (text.includes(' ')) {
                return;
            }
            event.preventDefault();
            const prefix = text.toLowerCase();
            const matches = COMMANDS.filter((command) => command.startsWith(prefix));
            if (matches.length === 1) {
                this.input.value = `${matches[0] ?? ''} `;
            } else if (matches.length > 1) {
                this.print(matches.join('  '));
            }
        }
    }

    private remember(line: string): void {
        if (!storable(line)) {
            this.cursor = this.history.length;
            return;
        }
        this.history = [...this.history.filter((item) => item !== line), line].slice(-MAX_HISTORY);
        this.cursor = this.history.length;
        saveHistory(this.history);
    }

    async run(line: string): Promise<void> {
        const parsed = parseLine(line);
        if (parsed === null) {
            return;
        }
        const shown = line.trim().slice(0, MAX_INPUT_CHARS);
        this.print(`> ${shown}`);
        this.remember(shown);
        const { command, args } = parsed;
        if (isHidden(command)) {
            this.print(...runHidden(command, args, this.host.random));
            return;
        }
        if (!isCommand(command)) {
            this.print(t('termOutUnknown'));
            return;
        }
        await this.dispatch(command, args);
    }

    private usage(command: Command): void {
        this.print(t(HELP[command]));
    }

    private async dispatch(command: Command, args: readonly string[]): Promise<void> {
        const { doc, me } = this.host;
        switch (command) {
            case 'help': {
                const topic = args[0]?.toLowerCase();
                if (topic !== undefined && isCommand(topic)) {
                    this.usage(topic);
                    return;
                }
                this.print(...COMMANDS.map((name) => t(HELP[name])), t('termHelpMore'));
                return;
            }
            case 'new': {
                rememberTitle(args.join(' ').slice(0, MAX_TITLE_CHARS));
                this.go('/new');
                return;
            }
            case 'next':
                this.go(nextPath(location.pathname));
                return;
            case 'random':
                this.go('/random');
                return;
            case 'open': {
                const target = args.length === 1 && args[0] !== undefined ? openTarget(args[0], location.origin) : null;
                if (target === null) {
                    this.print(args.length === 0 ? t(HELP.open) : t('termOutBadTarget'));
                    return;
                }
                this.go(target);
                return;
            }
            case 'search': {
                const path = searchPath(args);
                if (path === null) {
                    this.usage('search');
                    return;
                }
                this.go(path);
                return;
            }
            case 'browse': {
                const target = args.length === 0 ? '/browse' : BROWSE[args[0]?.toLowerCase() ?? ''];
                if (target === undefined || args.length > 1) {
                    this.usage('browse');
                    return;
                }
                this.go(target);
                return;
            }
            case 'ls':
                await this.list();
                return;
            case 'cat':
                await this.cat(args);
                return;
            case 'whoami': {
                if (me === null) {
                    this.print(t('termOutGuest'));
                    return;
                }
                const rank = me.rank === 'rich' || me.rank === 'elite' ? ` [${me.rank}]` : '';
                const joined = me.joined === null ? '' : ` · ${t('termOutJoined', { date: fullDateText(me.joined) })}`;
                this.print(`${me.username}${rank}${joined}`);
                return;
            }
            case 'inbox':
                if (me === null) {
                    this.print(t('termOutSignIn'));
                    return;
                }
                this.go('/inbox');
                return;
            case 'theme':
                await this.theme(args);
                return;
            case 'lang':
                await this.lang(args);
                return;
            case 'keys': {
                const choice = args[0]?.toLowerCase();
                if (args.length === 0) {
                    this.print(t(shortcutsOn() ? 'toastKeysOn' : 'toastKeysOff'));
                    return;
                }
                if (args.length > 1 || (choice !== 'on' && choice !== 'off')) {
                    this.usage('keys');
                    return;
                }
                if (!(await switchShortcuts(doc, choice === 'on'))) {
                    this.print(t('termOutFailed'));
                    return;
                }
                this.print(t(choice === 'on' ? 'toastKeysOn' : 'toastKeysOff'));
                return;
            }
            case 'banner':
                this.banner(args);
                return;
            case 'history':
                this.print(...this.history.map((item, index) => `${String(index + 1).padStart(3)}  ${item}`));
                return;
            case 'date':
                this.print(exactText(new Date()));
                return;
            case 'clear':
                this.log.replaceChildren();
                return;
            case 'exit':
                this.close();
                return;
        }
    }

    private async list(): Promise<void> {
        const outcome = await getJson(this.host.fetcher, '/j/recent', MAX_REPLY_BYTES, location.origin, { timeoutMs: FETCH_TIMEOUT_MS });
        const items = outcome.kind === 'ok' ? parseRecent(outcome.body) : null;
        if (items === null) {
            this.print(t('termOutFailed'));
            return;
        }
        if (items.length === 0) {
            this.print(t('termOutEmpty'));
            return;
        }
        const now = new Date();
        this.print(...items.map((item) => `${item.id}  ${clip(item.title === '' ? t('e2eUntitled') : item.title, 32)}  ${clip(item.author ?? t('metaAnonymous'), 24)}  ${relativeText(item.at, now, false)}`));
    }

    private async cat(args: readonly string[]): Promise<void> {
        const id = args[0] ?? '';
        if (args.length !== 1 || !PASTE_ID.test(id)) {
            this.usage('cat');
            return;
        }
        const outcome = await getJson(this.host.fetcher, `/j/peek/${id}`, MAX_REPLY_BYTES, location.origin, { timeoutMs: FETCH_TIMEOUT_MS });
        if (outcome.kind === 'gone') {
            this.print(t('termOutCatNo'));
            return;
        }
        const data = outcome.kind === 'ok' ? parsePeek(outcome.body, id) : null;
        if (data === null) {
            this.print(outcome.kind === 'ok' ? t('termOutCatNo') : t('termOutFailed'));
            return;
        }
        this.print(`:: ${data.title === '' ? t('e2eUntitled') : data.title}`, metaLine(data), ...data.head, t('termOutCatMore', { lines: data.lines }));
    }

    private async theme(args: readonly string[]): Promise<void> {
        const wanted = args[0]?.toLowerCase();
        const usable = usableThemes();
        if (wanted === undefined || args.length > 1 || !isTheme(wanted)) {
            this.print(...usable.map((theme) => `${theme === currentTheme() ? '*' : ' '} ${theme}`));
            return;
        }
        if (!usable.includes(wanted)) {
            this.print(FREE_THEMES.includes(wanted) ? t('termOutFailed') : t('termOutThemeRank'));
            return;
        }
        if (wanted !== currentTheme() && !(await switchTheme(this.host.doc, wanted))) {
            this.print(t('termOutFailed'));
            return;
        }
        this.print(t('toastThemeChanged', { theme: wanted }));
    }

    private async lang(args: readonly string[]): Promise<void> {
        const wanted = args[0];
        const code = LOCALES.find((locale) => locale.toLowerCase() === wanted?.toLowerCase());
        if (code === undefined || args.length > 1) {
            this.print(...LOCALES.map((locale) => `${locale.padEnd(6)}  ${localeName(locale)}`));
            return;
        }
        const outcome = await postForm(this.host.fetcher, '/language', { locale: code, return_to: location.pathname }, csrfToken(), location.origin);
        if (outcome.kind === 'failed') {
            this.print(t('termOutFailed'));
            return;
        }
        this.close();
        this.host.reload();
    }

    private banner(args: readonly string[]): void {
        let font = 'block';
        const words: string[] = [];
        for (let i = 0; i < args.length; i += 1) {
            const arg = args[i] ?? '';
            if (arg === '--font') {
                font = args[i + 1]?.toLowerCase() ?? '';
                i += 1;
                continue;
            }
            words.push(arg);
        }
        if (!(FONT_KEYS as readonly string[]).includes(font)) {
            this.print(FONT_KEYS.join('  '));
            return;
        }
        const result = renderBanner(words.join(' '), font);
        if (result.kind === 'ok') {
            this.print(...result.text.split('\n'));
            return;
        }
        this.print(result.kind === 'empty' ? t(HELP.banner) : problemText(result));
    }
}

let instance: Terminal | null = null;

export function openTerminal(host: TerminalHost): Terminal {
    if (instance === null || !instance.attached) {
        instance = new Terminal(host);
        instance.print(t('termTitle'));
    }
    instance.show();
    return instance;
}
