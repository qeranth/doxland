import { decodeBase64Url, encodeBase64Url } from '../lib/base64url';
import { t } from '../lib/i18n';
import { renderAllUnread } from '../lib/inbox';
import { isTheme, readIsland, type ThemeKey } from '../lib/islands';
import { closeMenu, openMenus } from '../lib/menu';
import { applyTheme } from '../lib/prefs';
import { SECTIONS, type Envelope, type RankName, type Role, type Section } from './protocol';

export interface ShellState {
    readonly lang: string;
    readonly dir: 'ltr' | 'rtl';
    readonly session: string;
    readonly role: Role;
    readonly rank: RankName | null;
    readonly assets: string | null;
    head: 'full' | 'compact';
    section: Section;
    theme: ThemeKey;
    crew: string | null;
}

const MARKER = /^[A-Za-z0-9_-]{43}$/;
const ASSETS = /^[0-9a-f]{64}$/;
const CREW = /^[a-z][a-z0-9]{1,4}$/;
const SESSION_LABEL = new TextEncoder().encode('doxland-nav-session-v1\u0000');
const ROLES: readonly Role[] = ['guest', 'user', 'moderator', 'admin'];

export async function sessionDigest(marker: string, subtle: SubtleCrypto | null = typeof crypto === 'object' && typeof crypto.subtle === 'object' ? crypto.subtle : null): Promise<string | null> {
    if (!MARKER.test(marker) || subtle === null) {
        return null;
    }
    const raw = decodeBase64Url(marker);
    if (raw === null || raw.length !== 32) {
        return null;
    }
    const input = new Uint8Array(SESSION_LABEL.length + raw.length);
    input.set(SESSION_LABEL, 0);
    input.set(raw, SESSION_LABEL.length);
    try {
        return encodeBase64Url(new Uint8Array(await subtle.digest('SHA-256', input)).subarray(0, 16));
    } catch {
        return null;
    }
}

function metaContent(doc: Document, name: string): string | null {
    const node = doc.querySelector(`meta[name="${name}"]`);
    return node instanceof HTMLMetaElement ? node.content : null;
}

function islandField(name: string): unknown {
    const me = readIsland('doxland-me');
    return typeof me === 'object' && me !== null ? Reflect.get(me, name) : undefined;
}

function isRole(value: unknown): value is Role {
    return typeof value === 'string' && (ROLES as readonly string[]).includes(value);
}

export async function readShell(doc: Document): Promise<ShellState | null> {
    const root = doc.documentElement;
    const marker = metaContent(doc, 'doxland-session');
    const session = marker === null || marker === '' ? 'guest' : await sessionDigest(marker);
    const signedIn = islandField('username') !== undefined;
    const roleAttribute = root.dataset['role'];
    const islandRole = islandField('role');
    const role: Role | null = isRole(roleAttribute) ? roleAttribute : !signedIn ? 'guest' : isRole(islandRole) ? islandRole : null;
    const rankAttribute = root.dataset['rank'] ?? islandField('rank');
    const rank = rankAttribute === 'rich' || rankAttribute === 'elite' ? rankAttribute : null;
    const assets = metaContent(doc, 'doxland-assets');
    const theme = root.dataset['theme'];
    const crew = islandField('crew');
    const header = doc.querySelector('header.site-head');
    const box = doc.querySelector('nav.nav-main')?.getAttribute('data-box') ?? 'new';
    if (session === null || role === null || (session === 'guest') !== (role === 'guest') || (root.dir !== 'ltr' && root.dir !== 'rtl') || root.lang === '' || !isTheme(theme) || header === null) {
        return null;
    }
    return {
        lang: root.lang,
        dir: root.dir,
        session,
        role,
        rank,
        assets: assets !== null && ASSETS.test(assets) ? assets : null,
        head: header.classList.contains('full') ? 'full' : 'compact',
        section: (SECTIONS as readonly string[]).includes(box) ? (box as Section) : 'new',
        theme,
        crew: typeof crew === 'string' && CREW.test(crew) ? crew : null,
    };
}

export type Mismatch = 'session' | 'locale' | 'assets' | null;

export function mismatch(state: ShellState, envelope: Envelope): Mismatch {
    if (envelope.shell.session !== state.session || envelope.shell.role !== state.role || envelope.shell.rank !== state.rank) {
        return 'session';
    }
    if (envelope.lang !== state.lang || envelope.dir !== state.dir) {
        return 'locale';
    }
    if (state.assets === null || envelope.shell.assets !== state.assets) {
        return 'assets';
    }
    return null;
}

function setMeta(doc: Document, selector: string, attribute: 'name' | 'property', key: string, value: string | null): void {
    const existing = doc.head.querySelector(selector);
    if (value === null) {
        existing?.remove();
        return;
    }
    if (existing instanceof HTMLMetaElement) {
        existing.content = value;
        return;
    }
    const meta = doc.createElement('meta');
    meta.setAttribute(attribute, key);
    meta.content = value;
    doc.head.append(meta);
}

function setCanonical(doc: Document, href: string | null): void {
    const existing = doc.head.querySelector('link[rel="canonical"]');
    if (href === null) {
        existing?.remove();
        return;
    }
    const link = existing instanceof HTMLLinkElement ? existing : doc.createElement('link');
    link.rel = 'canonical';
    link.href = href;
    if (!link.isConnected) {
        doc.head.append(link);
    }
}

function setCurrent(node: Element | null, current: boolean): void {
    if (node === null) {
        return;
    }
    if (current) {
        node.setAttribute('aria-current', 'page');
    } else {
        node.removeAttribute('aria-current');
    }
}

function linkPath(link: Element | null): string | null {
    const href = link?.getAttribute('href');
    if (href === undefined || href === null) {
        return null;
    }
    try {
        return new URL(href, location.origin).pathname;
    } catch {
        return null;
    }
}

function mainLink(doc: Document, section: Section): HTMLAnchorElement | null {
    const tagged = doc.querySelector(`nav.nav-main a[data-nav="${section}"]`);
    if (tagged instanceof HTMLAnchorElement) {
        return tagged;
    }
    const links = Array.from(doc.querySelectorAll('nav.nav-main > ul > li > a')).filter((link): link is HTMLAnchorElement => link instanceof HTMLAnchorElement);
    return links[SECTIONS.indexOf(section)] ?? null;
}

function accountLink(doc: Document, path: string): HTMLAnchorElement | null {
    for (const link of Array.from(doc.querySelectorAll('nav.nav-acct > ul > li > a'))) {
        if (link instanceof HTMLAnchorElement && linkPath(link) === path) {
            return link;
        }
    }
    return null;
}

function syncCrew(doc: Document, crew: string | null): void {
    const list = doc.querySelector('nav.nav-acct .menu-me > .menu-list');
    if (list === null) {
        return;
    }
    const existing = Array.from(list.querySelectorAll(':scope > li > a')).find((link) => /^\/crew\/[a-z][a-z0-9]{1,4}$/.test(linkPath(link) ?? ''));
    if (crew === null) {
        existing?.closest('li')?.remove();
        return;
    }
    if (existing instanceof HTMLAnchorElement) {
        existing.setAttribute('href', `/crew/${crew}`);
        return;
    }
    const settings = Array.from(list.querySelectorAll(':scope > li > a')).find((link) => linkPath(link) === '/account');
    const item = doc.createElement('li');
    const link = doc.createElement('a');
    link.setAttribute('href', `/crew/${crew}`);
    link.textContent = t('navMyCrew');
    item.append(link);
    list.insertBefore(item, settings?.closest('li') ?? null);
}

function syncFooter(doc: Document, url: string): void {
    for (const input of Array.from(doc.querySelectorAll('.site-foot form[data-theme-form] input[name="return_to"]'))) {
        if (input instanceof HTMLInputElement) {
            input.value = url;
        }
    }
}

export function applyShell(doc: Document, state: ShellState, envelope: Envelope): { readonly themeChanged: boolean } {
    const { shell, head } = envelope;
    doc.title = envelope.title;
    setMeta(doc, 'meta[name="robots"]', 'name', 'robots', head.robots);
    setCanonical(doc, head.canonical);
    setMeta(doc, 'meta[property="og:title"]', 'property', 'og:title', head.og?.title ?? 'doxland');
    setMeta(doc, 'meta[property="og:description"]', 'property', 'og:description', head.og?.description ?? null);
    const image = head.og?.image ?? new URL('/og/default.png', location.origin).href;
    setMeta(doc, 'meta[property="og:image"]', 'property', 'og:image', image);
    setMeta(doc, 'meta[name="twitter:image"]', 'name', 'twitter:image', image);
    const section = shell.section ?? 'new';
    for (const name of SECTIONS) {
        const link = mainLink(doc, name);
        setCurrent(link, shell.section === name && (name !== 'new' || linkPath(link) === envelope.url));
    }
    setCurrent(accountLink(doc, '/login'), shell.account === 'login');
    setCurrent(accountLink(doc, '/inbox'), shell.account === 'inbox');
    doc.querySelector('nav.nav-acct .menu-me > summary')?.classList.toggle('current', shell.account === 'me');
    renderAllUnread(doc, shell.unread);
    if (shell.crew !== state.crew) {
        syncCrew(doc, shell.crew);
        state.crew = shell.crew;
    }
    for (const menu of openMenus(doc)) {
        if (menu.closest('header.site-head') !== null) {
            closeMenu(menu, false);
        }
    }
    syncFooter(doc, envelope.url);
    state.section = section;
    const themeChanged = shell.theme !== state.theme;
    if (themeChanged) {
        applyTheme(doc, shell.theme);
        state.theme = shell.theme;
    }
    return { themeChanged };
}

export function focusTarget(root: HTMLElement, focus: string | null): HTMLElement {
    const named = focus === null ? null : root.ownerDocument.getElementById(focus);
    if (named instanceof HTMLElement && root.contains(named)) {
        return named;
    }
    const heading = root.querySelector('h1, h2');
    return heading instanceof HTMLElement ? heading : root;
}

export function moveFocus(target: HTMLElement): void {
    if (!target.hasAttribute('tabindex') && !target.matches('a[href], button, input, select, textarea, summary')) {
        target.setAttribute('tabindex', '-1');
    }
    target.focus({ preventScroll: true });
}

export function formFocus(root: HTMLElement): HTMLElement | null {
    const summary = root.querySelector('#form-errors, [data-error-summary], .error-summary');
    if (summary instanceof HTMLElement) {
        return summary;
    }
    const invalid = root.querySelector('[aria-invalid="true"]');
    return invalid instanceof HTMLElement ? invalid : null;
}

export class Announcer {
    private node: HTMLElement | null = null;
    private timer: ReturnType<typeof setTimeout> | null = null;

    constructor(private readonly doc: Document) {}

    say(message: string): void {
        const node = this.region();
        if (this.timer !== null) {
            clearTimeout(this.timer);
        }
        node.textContent = '';
        this.timer = setTimeout(() => {
            this.timer = null;
            node.textContent = message;
        }, 50);
    }

    private region(): HTMLElement {
        if (this.node?.isConnected === true) {
            return this.node;
        }
        const existing = this.doc.getElementById('nav-status');
        if (existing instanceof HTMLElement) {
            this.node = existing;
            return existing;
        }
        const node = this.doc.createElement('div');
        node.id = 'nav-status';
        node.className = 'sr-only';
        node.setAttribute('role', 'status');
        node.setAttribute('aria-live', 'polite');
        this.doc.body.append(node);
        this.node = node;
        return node;
    }
}
