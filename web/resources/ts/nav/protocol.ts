import { readCapped } from '../lib/http';
import { THEMES, type ThemeKey } from '../lib/islands';

export const NAV_TYPE = 'application/vnd.doxland.nav+json';
export const NAV_VERSION = 1;
export const NAV_DEADLINE_MS = 15_000;
export const MAX_MAIN_BYTES = 2 * 1024 * 1024;
export const MAX_ENVELOPE_BYTES = MAX_MAIN_BYTES + 65_536;
export const STATUSES = [200, 400, 403, 404, 409, 410, 419, 422, 429, 503] as const;
export const SECTIONS = ['new', 'browse', 'search'] as const;
export const CLASSES = ['public', 'private', 'protected', 'secret'] as const;
export const LOCALES = ['ar', 'bn', 'cs', 'de', 'en', 'es', 'fa', 'fil', 'fr', 'hi', 'id', 'it', 'ja', 'ko', 'ms', 'nl', 'pl', 'pt-BR', 'ro', 'ru', 'sw', 'th', 'tr', 'uk', 'ur', 'vi', 'zh-CN'] as const;

export type Status = (typeof STATUSES)[number];
export type Section = (typeof SECTIONS)[number];
export type PageClass = (typeof CLASSES)[number];
export type Purpose = 'navigate' | 'prefetch';
export type Role = 'guest' | 'user' | 'moderator' | 'admin';
export type RankName = 'rich' | 'elite';

export interface OpenGraph {
    readonly title: string;
    readonly description: string | null;
    readonly image: string;
}

export interface ShellValues {
    readonly head: 'full' | 'compact';
    readonly section: Section | null;
    readonly account: 'login' | 'inbox' | 'me' | null;
    readonly session: string;
    readonly role: Role;
    readonly rank: RankName | null;
    readonly unread: number;
    readonly crew: string | null;
    readonly theme: ThemeKey;
    readonly assets: string;
}

export interface PageValues {
    readonly modules: readonly string[];
    readonly class: PageClass;
    readonly tabs: string | null;
    readonly focus: string | null;
}

export interface Envelope {
    readonly v: 1;
    readonly status: Status;
    readonly url: string;
    readonly title: string;
    readonly lang: string;
    readonly dir: 'ltr' | 'rtl';
    readonly head: { readonly robots: 'noindex' | 'noindex, nofollow' | null; readonly canonical: string | null; readonly og: OpenGraph | null };
    readonly shell: ShellValues;
    readonly page: PageValues;
    readonly main: string;
}

const TOP = ['v', 'status', 'url', 'title', 'lang', 'dir', 'head', 'shell', 'page', 'main'] as const;
const HEAD = ['robots', 'canonical', 'og'] as const;
const OG = ['title', 'description', 'image'] as const;
const SHELL = ['head', 'section', 'account', 'session', 'role', 'rank', 'unread', 'crew', 'theme', 'assets'] as const;
const PAGE = ['modules', 'class', 'tabs', 'focus'] as const;
const PATH = /^\/(?!\/)[^?#\s\\]*$/;
const SESSION = /^[A-Za-z0-9_-]{22}$/;
const ASSETS = /^[0-9a-f]{64}$/;
const CREW = /^[a-z][a-z0-9]{1,4}$/;
const MODULE = /^[a-z][a-z0-9-]{0,31}$/;
const TABS = /^[a-z_]{1,24}$/;
const FOCUS = /^[A-Za-z][A-Za-z0-9_-]{0,63}$/;
const MAX_URL = 2048;
const MAX_TITLE = 300;
const MAX_UNREAD = 99_999;
const MAX_MODULES = 3;

type Json = Readonly<Record<string, unknown>>;

function exact(value: unknown, members: readonly string[]): Json | null {
    if (typeof value !== 'object' || value === null || Array.isArray(value)) {
        return null;
    }
    const keys = Object.keys(value);
    return keys.length === members.length && keys.every((key, index) => key === members[index]) ? (value as Json) : null;
}

function text(value: unknown, min: number, max: number): value is string {
    return typeof value === 'string' && value.length >= min && value.length <= max && !value.includes('\u0000');
}

function oneOf<T extends string | number>(value: unknown, list: readonly T[]): value is T {
    return (list as readonly unknown[]).includes(value);
}

export function absoluteUrl(value: unknown): value is string {
    if (!text(value, 1, MAX_URL)) {
        return false;
    }
    try {
        const url = new URL(value);
        return (url.protocol === 'https:' || url.protocol === 'http:') && url.username === '' && url.password === '' && url.hash === '' && url.href === value;
    } catch {
        return false;
    }
}

function parseOg(value: unknown): OpenGraph | null | undefined {
    if (value === null) {
        return null;
    }
    const og = exact(value, OG);
    if (og === null) {
        return undefined;
    }
    const { title, description, image } = og;
    if (!text(title, 1, MAX_TITLE) || (description !== null && !text(description, 0, MAX_TITLE)) || !absoluteUrl(image)) {
        return undefined;
    }
    return { title, description, image };
}

function parseHead(value: unknown): Envelope['head'] | null {
    const head = exact(value, HEAD);
    if (head === null) {
        return null;
    }
    const { robots, canonical } = head;
    const og = parseOg(head['og']);
    if ((robots !== null && robots !== 'noindex' && robots !== 'noindex, nofollow') || (canonical !== null && !absoluteUrl(canonical)) || og === undefined) {
        return null;
    }
    return { robots, canonical, og };
}

function parseShell(value: unknown): ShellValues | null {
    const shell = exact(value, SHELL);
    if (shell === null) {
        return null;
    }
    const { head, section, account, session, role, rank, unread, crew, theme, assets } = shell;
    if (
        (head !== 'full' && head !== 'compact') ||
        (section !== null && !oneOf(section, SECTIONS)) ||
        (account !== null && account !== 'login' && account !== 'inbox' && account !== 'me') ||
        typeof session !== 'string' ||
        (session !== 'guest' && !SESSION.test(session)) ||
        !oneOf(role, ['guest', 'user', 'moderator', 'admin'] as const) ||
        (rank !== null && rank !== 'rich' && rank !== 'elite') ||
        typeof unread !== 'number' ||
        !Number.isInteger(unread) ||
        unread < 0 ||
        unread > MAX_UNREAD ||
        (crew !== null && (typeof crew !== 'string' || !CREW.test(crew))) ||
        !oneOf(theme, THEMES) ||
        typeof assets !== 'string' ||
        !ASSETS.test(assets) ||
        (session === 'guest') !== (role === 'guest')
    ) {
        return null;
    }
    return { head, section, account, session, role, rank, unread, crew, theme, assets };
}

function parsePage(value: unknown): PageValues | null {
    const page = exact(value, PAGE);
    if (page === null) {
        return null;
    }
    const { modules, tabs, focus } = page;
    const pageClass = page['class'];
    if (!Array.isArray(modules) || modules.length > MAX_MODULES || !modules.every((name) => typeof name === 'string' && MODULE.test(name)) || new Set(modules).size !== modules.length) {
        return null;
    }
    if (!oneOf(pageClass, CLASSES) || (tabs !== null && (typeof tabs !== 'string' || !TABS.test(tabs))) || (focus !== null && (typeof focus !== 'string' || !FOCUS.test(focus)))) {
        return null;
    }
    return { modules: modules as readonly string[], class: pageClass, tabs, focus };
}

export function utf8Length(value: string): number {
    let bytes = 0;
    for (let i = 0; i < value.length; i += 1) {
        const code = value.charCodeAt(i);
        if (code < 0x80) {
            bytes += 1;
        } else if (code < 0x800) {
            bytes += 2;
        } else if (code >= 0xd800 && code <= 0xdbff && i + 1 < value.length) {
            bytes += 4;
            i += 1;
        } else {
            bytes += 3;
        }
    }
    return bytes;
}

export function parseEnvelope(body: string): Envelope | null {
    if (body.length > MAX_ENVELOPE_BYTES) {
        return null;
    }
    let data: unknown;
    try {
        data = JSON.parse(body);
    } catch {
        return null;
    }
    const top = exact(data, TOP);
    if (top === null) {
        return null;
    }
    const { v, status, url, title, lang, dir, main } = top;
    const head = parseHead(top['head']);
    const shell = parseShell(top['shell']);
    const page = parsePage(top['page']);
    if (
        v !== NAV_VERSION ||
        !oneOf(status, STATUSES) ||
        !text(url, 1, MAX_URL) ||
        !PATH.test(url) ||
        !text(title, 1, MAX_TITLE) ||
        !oneOf(lang, LOCALES) ||
        (dir !== 'ltr' && dir !== 'rtl') ||
        head === null ||
        shell === null ||
        page === null ||
        typeof main !== 'string' ||
        utf8Length(main) > MAX_MAIN_BYTES
    ) {
        return null;
    }
    return { v: 1, status, url, title, lang, dir, head, shell, page, main };
}

export function raiseClass(server: PageClass, floor: PageClass): PageClass {
    return CLASSES.indexOf(floor) > CLASSES.indexOf(server) ? floor : server;
}

export function cacheable(pageClass: PageClass): boolean {
    return pageClass === 'public' || pageClass === 'private';
}

export interface NavRequest {
    readonly method: 'GET' | 'POST';
    readonly path: string;
    readonly query: string;
    readonly purpose: Purpose;
    readonly signedIn: boolean;
    readonly body: FormData | URLSearchParams | null;
}

export function requestUrl(origin: string, path: string, query = ''): string | null {
    let url: URL;
    try {
        url = new URL(path, origin);
    } catch {
        return null;
    }
    if (url.origin !== origin || url.username !== '' || url.password !== '' || !PATH.test(url.pathname) || url.pathname.length > MAX_URL) {
        return null;
    }
    return `${origin}${url.pathname}${query === '' ? '' : `?${query}`}`;
}

export function requestInit(request: NavRequest, signal: AbortSignal): RequestInit {
    return {
        method: request.method,
        mode: 'same-origin',
        credentials: 'same-origin',
        redirect: 'follow',
        referrerPolicy: 'no-referrer',
        cache: request.signedIn || request.method === 'POST' ? 'no-store' : 'no-cache',
        headers: { 'X-Doxland-Nav': String(NAV_VERSION), 'X-Doxland-Nav-Purpose': request.purpose, Accept: NAV_TYPE },
        body: request.body,
        signal,
    };
}

export type Answer =
    | { readonly kind: 'envelope'; readonly envelope: Envelope; readonly text: string; readonly redirected: boolean; readonly fragment?: () => DocumentFragment | null }
    | { readonly kind: 'refused' }
    | { readonly kind: 'full'; readonly url: string | null }
    | { readonly kind: 'offline' }
    | { readonly kind: 'aborted' };

export type Fetcher = (input: string, init: RequestInit) => Promise<Response>;

const NAV_CONTENT = /^application\/vnd\.doxland\.nav\+json[ \t]*(?:;[ \t]*charset=utf-8[ \t]*)?$/i;

function finalPath(response: Response, origin: string): string | null {
    if (response.url === '') {
        return null;
    }
    try {
        const url = new URL(response.url);
        return url.origin === origin && PATH.test(url.pathname) ? url.pathname : null;
    } catch {
        return null;
    }
}

function drain(response: Response): void {
    if (response.body !== null && !response.bodyUsed) {
        response.body.cancel().catch(() => undefined);
    }
}

export async function exchange(fetcher: Fetcher, request: NavRequest, origin: string, signal: AbortSignal): Promise<Answer> {
    const url = requestUrl(origin, request.path, request.query);
    if (url === null) {
        return { kind: 'full', url: null };
    }
    const deadline = AbortSignal.any([signal, AbortSignal.timeout(NAV_DEADLINE_MS)]);
    let response: Response;
    try {
        response = await fetcher(url, requestInit(request, deadline));
    } catch {
        if (signal.aborted) {
            return { kind: 'aborted' };
        }
        return typeof navigator === 'object' && navigator.onLine === false ? { kind: 'offline' } : { kind: 'full', url: null };
    }
    if (response.type !== 'basic' && response.type !== 'default') {
        drain(response);
        return { kind: 'full', url: null };
    }
    const landed = finalPath(response, origin);
    if (response.status === 204 && request.purpose === 'prefetch') {
        drain(response);
        return { kind: 'refused' };
    }
    if (response.status !== 200 || !NAV_CONTENT.test(response.headers.get('content-type') ?? '') || response.headers.get('x-doxland-nav') !== String(NAV_VERSION)) {
        drain(response);
        return { kind: 'full', url: response.redirected ? landed : null };
    }
    const read = await readCapped(response, MAX_ENVELOPE_BYTES);
    if (signal.aborted) {
        return { kind: 'aborted' };
    }
    if (read.kind !== 'text') {
        return { kind: 'full', url: null };
    }
    const envelope = parseEnvelope(read.text);
    if (envelope === null) {
        return { kind: 'full', url: response.redirected ? landed : null };
    }
    return { kind: 'envelope', envelope, text: read.text, redirected: response.redirected };
}
