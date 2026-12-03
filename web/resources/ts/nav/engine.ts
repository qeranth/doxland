import { holdErrors, releaseErrors, type HeldErrors } from '../lib/form-motion';
import { forgetLink } from '../lib/fragment';
import { t } from '../lib/i18n';
import type { Me, Prefs } from '../lib/islands';
import { toast } from '../lib/toast';
import { formTarget, freshToken, markPending, planForm, submitterOf, withToken, type Submitter } from './forms';
import { tokens as readMotion } from '../motion/ease';
import { idle, yieldTask } from '../motion/frame';
import { InkGlide, phoneLayout } from '../motion/glide';
import { Progress } from '../motion/progress';
import { refresh } from '../motion/rects';
import { Transitions, type Direction } from '../motion/transitions';
import { warmFaces, warmFonts } from './fonts';
import { domVariant, headTemplate, rebuildHeader, type HeadVariant } from './header';
import { loadScroll, MAX_INDEX, MemoryCache, newKey, overlayEntry, readEntry, saveScroll, type CacheKeyParts, type EntryState } from './history';
import { installNavPolicy, parseMain } from './parse';
import { pinned, setSubmitting, type PinnedLoader } from './pages';
import { Prefetcher } from './prefetch';
import { CLASSES, exchange, parseEnvelope, type Answer, type Envelope, type Fetcher, type NavRequest, type PageClass, type Section } from './protocol';
import type { NavigateOptions, PageContext, PageHandle, PageInit } from './registry';
import { Announcer, applyShell, focusTarget, formFocus, mismatch, moveFocus, readShell, type ShellState } from './shell';

export type NavState = 'off' | 'idle' | 'pending' | 'swapping';

export interface EngineOptions {
    readonly doc: Document;
    readonly loader: PinnedLoader | null;
    readonly fetcher: Fetcher;
    readonly me: Me | null;
    readonly prefs: Prefs;
}

interface Running {
    readonly name: string;
    readonly controller: AbortController;
    handle: PageHandle | null;
}

interface Visit {
    readonly url: URL;
    readonly history: 'push' | 'replace' | 'pop';
    readonly entry: EntryState | null;
    readonly keepScroll: boolean;
    readonly source: Element | null;
    readonly request: NavRequest;
    readonly form: HTMLFormElement | null;
    readonly submitter: Submitter | null;
}

const BROWSE = /^\/(?:browse(?:\/after\/[^/]+)?|trending|best(?:\/[^/]+)?|following(?:\/after\/[^/]+)?|archive(?:\/.+)?|live(?:\/after\/[^/]+)?|today(?:\/[^/]+)?|days(?:\/after\/[^/]+)?)$/;
const SEARCH = /^\/search(?:\/.*)?$/;
const MACHINE_PREFIX = /^\/(?:raw|api|up|i|e|og|j|build|icons|manifest|feed|admin|storage)(?:\/|$)|^\/dm\/live(?:\/|$)/;
const MACHINE_SUFFIX = /\.(?:atom|svg|png|ico|txt|json|webmanifest|xml|js|css|wasm)$/i;
const MACHINE_EXACT = /^\/p\/[^/]+\/(?:download|qr\.svg|embed)$|^\/account\/2fa\/qr\.svg$|^\/account\/keyring\/wrap$|^\/logout$/;
const ID_HASH = /^#[A-Za-z][A-Za-z0-9_-]{0,63}$/;
const SCROLL_SAVE_MS = 150;
const LOADING_ANNOUNCE_MS = 1000;
const PROTECTED: ReadonlySet<PageClass> = new Set(['protected', 'secret']);

function scrubLinks(root: HTMLElement): void {
    for (const node of root.querySelectorAll('[href*="#"], [action*="#"], [data-fragment-url]')) {
        for (const name of ['href', 'action']) {
            const value = node.getAttribute(name);
            const hash = value === null ? -1 : value.indexOf('#');
            if (value !== null && hash !== -1) {
                node.setAttribute(name, value.slice(0, hash));
            }
        }
        if (node.hasAttribute('data-fragment-url')) {
            node.textContent = '';
        }
    }
}

export function sectionOf(path: string): Section {
    if (BROWSE.test(path)) {
        return 'browse';
    }
    return SEARCH.test(path) ? 'search' : 'new';
}

export function machinePath(path: string): boolean {
    return MACHINE_PREFIX.test(path) || MACHINE_SUFFIX.test(path) || MACHINE_EXACT.test(path);
}

export function engineSupported(win: typeof globalThis = globalThis): boolean {
    return (
        typeof win.fetch === 'function' &&
        typeof win.AbortController === 'function' &&
        typeof win.AbortSignal === 'function' &&
        typeof Reflect.get(win.AbortSignal, 'any') === 'function' &&
        typeof Reflect.get(win.AbortSignal, 'timeout') === 'function' &&
        typeof win.history === 'object' &&
        typeof win.history.pushState === 'function' &&
        typeof win.DOMParser === 'function'
    );
}

function sameEntry(a: URL, b: URL): boolean {
    return a.pathname === b.pathname && a.search === b.search;
}

export class Engine {
    private state: NavState = 'off';
    private shell: ShellState | null = null;
    private readonly cache = new MemoryCache();
    private readonly announcer: Announcer;
    private readonly transitions: Transitions;
    private readonly progress: Progress;
    private prefetcher: Prefetcher | null = null;
    private box: InkGlide | null = null;
    private boxTarget: Section = 'new';
    private tabs: { readonly nav: HTMLElement; readonly glide: InkGlide } | null = null;
    private running: Running[] = [];
    private pageClass: PageClass = 'private';
    private entry: EntryState = { dx: 1, k: '00000000', i: 0 };
    private navId = 0;
    private pendingController: AbortController | null = null;
    private loadingTimer: ReturnType<typeof setTimeout> | null = null;
    private scrollTimer: ReturnType<typeof setTimeout> | null = null;
    private headDom: HeadVariant = 'compact';
    private readonly lifetime = new AbortController();
    private readonly pendingForms = new WeakSet<HTMLFormElement>();
    private path = '/';

    constructor(private readonly options: EngineOptions) {
        this.announcer = new Announcer(options.doc);
        this.transitions = new Transitions(options.doc);
        this.progress = new Progress(options.doc);
    }

    status(): NavState {
        return this.state;
    }

    async start(): Promise<boolean> {
        const doc = this.options.doc;
        const main = this.main();
        if (main === null || main.dataset['class'] === undefined || machinePath(location.pathname) || this.options.loader === null || !engineSupported() || !installNavPolicy()) {
            return false;
        }
        const shell = await readShell(doc);
        if (shell === null) {
            return false;
        }
        this.shell = shell;
        this.path = location.pathname;
        this.boxTarget = shell.section;
        this.pageClass = (CLASSES as readonly string[]).includes(main.dataset['class'] ?? '') ? (main.dataset['class'] as PageClass) : 'protected';
        const signal = this.lifetime.signal;
        const existing = readEntry(history.state);
        this.entry = existing ?? { dx: 1, k: newKey(), i: 0 };
        if (existing === null) {
            history.replaceState(this.entry, '', location.href);
        }
        history.scrollRestoration = 'manual';
        this.headDom = domVariant(doc) ?? shell.head;
        this.box = this.boxFor();
        this.bindTabs(main);
        this.watchLayout(signal);
        addEventListener('click', (event) => this.onClick(event), { signal });
        addEventListener('submit', (event) => this.onSubmit(event), { signal });
        addEventListener('popstate', (event) => this.onPop(event), { signal });
        addEventListener('scroll', () => this.onScroll(), { signal, passive: true });
        addEventListener('pagehide', () => this.onHide(), { signal });
        addEventListener('pageshow', (event) => this.onShow(event), { signal });
        this.prefetcher = new Prefetcher(doc, {
            target: (link) => {
                const url = this.linkTarget(link);
                return url === null || url.pathname === location.pathname || url.hash !== '' ? null : url.pathname;
            },
            request: (path, abort) => exchange(this.options.fetcher, this.request('GET', path, '', 'prefetch', null), location.origin, abort).then((answer) => this.prepared(answer)),
            pending: () => this.state === 'pending',
        });
        this.prefetcher.bind(signal);
        this.setState('idle');
        void this.initModules(this.moduleNames(main), main, false);
        idle(() => {
            warmFaces(doc);
        }, 2000);
        return true;
    }

    navigate(path: string, options: NavigateOptions = {}): void {
        let url: URL;
        try {
            url = new URL(path, location.href);
        } catch {
            return;
        }
        if (this.state === 'off' || this.urlTarget(url) === null) {
            location.assign(url.href);
            return;
        }
        void this.visit({
            url,
            history: options.replace === true || sameEntry(url, new URL(location.href)) ? 'replace' : 'push',
            entry: null,
            keepScroll: options.keepScroll === true,
            source: null,
            request: this.request('GET', url.pathname, '', 'navigate', null),
            form: null,
            submitter: null,
        });
    }

    reload(): void {
        this.navigate(location.pathname + location.hash, { replace: true, keepScroll: true });
    }

    submit(form: HTMLFormElement, submitter: Submitter | null): void {
        if (this.state === 'off') {
            HTMLFormElement.prototype.requestSubmit.call(form, submitter);
            return;
        }
        this.submitInPlace(form, submitter);
    }

    private prepared(answer: Answer): Answer {
        if (answer.kind !== 'envelope' || answer.envelope.status !== 200 || PROTECTED.has(answer.envelope.page.class)) {
            return answer;
        }
        const envelope = answer.envelope;
        for (const name of envelope.page.modules) {
            this.options.loader?.warm(name);
        }
        let parsed: DocumentFragment | null = null;
        let used = false;
        const cancel = idle(() => {
            if (!used) {
                parsed = parseMain(envelope.main, this.options.doc, location.origin);
                if (parsed !== null) {
                    warmFonts(this.options.doc, parsed);
                }
            }
        });
        return {
            ...answer,
            fragment: () => {
                if (used) {
                    return null;
                }
                used = true;
                cancel();
                return parsed;
            },
        };
    }

    private watchLayout(signal: AbortSignal): void {
        if (typeof matchMedia !== 'function') {
            return;
        }
        for (const query of ['(max-width: 639.98px)', '(min-width: 640px) and (pointer: coarse) and (max-height: 499.98px)']) {
            matchMedia(query).addEventListener(
                'change',
                () => {
                    const shell = this.shell;
                    if (shell === null || phoneLayout() || shell.head === this.headDom || this.state !== 'idle') {
                        return;
                    }
                    if (rebuildHeader(this.options.doc, shell.head)) {
                        this.headDom = shell.head;
                        this.box?.release();
                        this.box = this.boxFor();
                        this.setBox(this.boxTarget);
                    }
                },
                { signal },
            );
        }
    }

    private main(): HTMLElement | null {
        const main = this.options.doc.getElementById('main');
        return main instanceof HTMLElement && main.localName === 'main' ? main : null;
    }

    private setState(next: NavState): void {
        this.state = next;
        this.options.doc.documentElement.dataset['nav'] = next;
    }

    private moduleNames(main: HTMLElement): string[] {
        return (main.dataset['modules'] ?? '')
            .split(',')
            .map((name) => name.trim())
            .filter((name) => name !== '')
            .slice(0, 3);
    }

    private request(method: 'GET' | 'POST', path: string, query: string, purpose: 'navigate' | 'prefetch', body: FormData | URLSearchParams | null): NavRequest {
        return { method, path, query, purpose, signedIn: this.shell?.session !== 'guest', body };
    }

    private urlTarget(url: URL): URL | null {
        if ((url.protocol !== 'http:' && url.protocol !== 'https:') || url.origin !== location.origin || url.username !== '' || url.password !== '' || url.search !== '' || machinePath(url.pathname)) {
            return null;
        }
        return url;
    }

    private linkTarget(link: HTMLAnchorElement): URL | null {
        if (link.hasAttribute('download') || (link.target !== '' && link.target !== '_self') || /(?:^|\s)external(?:\s|$)/i.test(link.rel)) {
            return null;
        }
        if (link.closest('[data-nav="reload"], [data-user-content]') !== null || link.closest('header.site-head, main#main, footer.site-foot, #toasts') === null) {
            return null;
        }
        const raw = link.getAttribute('href') ?? '';
        if (raw === '' || raw.startsWith('#')) {
            return null;
        }
        let url: URL;
        try {
            url = new URL(raw, location.href);
        } catch {
            return null;
        }
        if (this.urlTarget(url) === null) {
            return null;
        }
        if (url.hash !== '' && sameEntry(url, new URL(location.href))) {
            return null;
        }
        return url;
    }

    private onClick(event: MouseEvent): void {
        if (this.state === 'off' || event.defaultPrevented || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) {
            return;
        }
        const target = event.target;
        const link = target instanceof Element ? target.closest('a[href]') : null;
        if (!(link instanceof HTMLAnchorElement)) {
            return;
        }
        const url = this.linkTarget(link);
        if (url === null) {
            return;
        }
        event.preventDefault();
        void this.visit({
            url,
            history: sameEntry(url, new URL(location.href)) ? 'replace' : 'push',
            entry: null,
            keepScroll: false,
            source: link,
            request: this.request('GET', url.pathname, '', 'navigate', null),
            form: null,
            submitter: null,
        });
    }

    private onSubmit(event: SubmitEvent): void {
        const form = event.target;
        if (this.state === 'off' || event.defaultPrevented || !(form instanceof HTMLFormElement)) {
            return;
        }
        const submitter = submitterOf(event);
        if (form.closest('[data-nav="reload"]') !== null || submitter?.closest('[data-nav="reload"]') != null || form.closest('header.site-head, main#main, footer.site-foot') === null) {
            return;
        }
        const action = formTarget(form, submitter, location.origin);
        if (action === null || this.urlTarget(new URL(action.pathname, location.origin)) === null) {
            return;
        }
        if (this.pendingForms.has(form)) {
            event.preventDefault();
            return;
        }
        const plan = planForm(form, submitter, action);
        if (plan === null) {
            return;
        }
        event.preventDefault();
        this.submitInPlace(form, submitter);
    }

    private submitInPlace(form: HTMLFormElement, submitter: Submitter | null): void {
        const action = formTarget(form, submitter, location.origin);
        const plan = action === null ? null : planForm(form, submitter, action);
        if (action === null || plan === null || this.pendingForms.has(form)) {
            return;
        }
        this.cache.clear();
        this.prefetcher?.clear();
        if (plan.method === 'GET') {
            void this.visit({
                url: new URL(action.pathname, location.origin),
                history: 'push',
                entry: null,
                keepScroll: false,
                source: submitter ?? form,
                request: this.request('GET', plan.path, plan.query, 'navigate', null),
                form,
                submitter,
            });
            return;
        }
        this.pendingForms.add(form);
        markPending(submitter, true);
        const url = new URL(location.href);
        if (action.hash !== '') {
            url.hash = action.hash;
        }
        void this.visit({
            url,
            history: 'replace',
            entry: null,
            keepScroll: true,
            source: submitter ?? form,
            request: this.request('POST', plan.path, '', 'navigate', plan.body),
            form,
            submitter,
        }).finally(() => {
            this.pendingForms.delete(form);
            markPending(submitter, false);
        });
    }

    private onPop(event: PopStateEvent): void {
        if (this.state === 'off') {
            return;
        }
        const entry = readEntry(event.state);
        const url = new URL(location.href);
        if (entry === null) {
            if (url.pathname === this.path) {
                return;
            }
            this.fullLoad(url, true);
            return;
        }
        if (entry.k === this.entry.k && url.pathname === this.path) {
            return;
        }
        this.saveScrollNow();
        void this.visit({
            url,
            history: 'pop',
            entry,
            keepScroll: false,
            source: null,
            request: this.request('GET', url.pathname, '', 'navigate', null),
            form: null,
            submitter: null,
        });
    }

    private onScroll(): void {
        if (this.scrollTimer !== null) {
            return;
        }
        this.scrollTimer = setTimeout(() => {
            this.scrollTimer = null;
            if (this.state === 'idle') {
                this.saveScrollNow();
            }
        }, SCROLL_SAVE_MS);
    }

    private saveScrollNow(): void {
        saveScroll(this.entry.k, scrollX, scrollY);
    }

    private onHide(): void {
        this.saveScrollNow();
        this.destroyRunning();
    }

    private onShow(event: PageTransitionEvent): void {
        const main = this.main();
        if (event.persisted && main !== null && this.running.length === 0) {
            void this.initModules(this.moduleNames(main), main, false);
        }
    }

    private cacheParts(path: string): CacheKeyParts {
        const shell = this.shell;
        return { path, lang: shell?.lang ?? '', session: shell?.session ?? '', assets: shell?.assets ?? '' };
    }

    private boxItem(section: Section): Element | null {
        const doc = this.options.doc;
        return doc.querySelector(`header.site-head nav.nav-main a[data-nav="${section}"]`) ?? doc.querySelectorAll('header.site-head nav.nav-main > ul > li > a')[['new', 'browse', 'search'].indexOf(section)] ?? null;
    }

    private glideBox(section: Section): void {
        const box = this.box;
        if (box === null || section === this.boxTarget) {
            return;
        }
        const from = this.boxItem(this.boxTarget);
        const to = this.boxItem(section);
        this.boxTarget = section;
        if (from === null || to === null) {
            this.setBox(section);
            return;
        }
        void box.glide(from, to, () => {
            this.setBox(section);
        });
    }

    private setBox(section: Section): void {
        this.options.doc.querySelector('header.site-head nav.nav-main')?.setAttribute('data-box', section);
    }

    private bindTabs(main: HTMLElement): void {
        const nav = main.querySelector('.tabs[data-tabs]');
        if (this.tabs?.nav === nav) {
            return;
        }
        this.tabs?.glide.stop();
        this.tabs?.glide.release();
        if (!(nav instanceof HTMLElement)) {
            this.tabs = null;
            return;
        }
        const glide = new InkGlide(nav, 'tabs-ink');
        this.tabs = { nav, glide };
        idle(() => {
            if (this.tabs?.glide === glide && nav.isConnected) {
                glide.prepare();
            }
        });
    }

    private tabItems(nav: Element): HTMLAnchorElement[] {
        return Array.from(nav.querySelectorAll(':scope > ul:not(.tabs-ink) > li:not(.tab-aside) > a')).filter((link): link is HTMLAnchorElement => link instanceof HTMLAnchorElement);
    }

    private tabCurrent(nav: Element): HTMLAnchorElement | null {
        return this.tabItems(nav).find((link) => link.getAttribute('aria-current') === 'page') ?? null;
    }

    private glideTab(to: HTMLAnchorElement): void {
        const tabs = this.tabs;
        if (tabs === null || !tabs.nav.contains(to) || to.parentElement?.classList.contains('tab-aside') === true) {
            return;
        }
        const from = tabs.glide.current() ?? this.tabCurrent(tabs.nav);
        if (from === null || from === to) {
            return;
        }
        void tabs.glide.glide(from, to, () => {
            for (const link of this.tabItems(tabs.nav)) {
                if (link === to) {
                    link.setAttribute('aria-current', 'page');
                } else {
                    link.removeAttribute('aria-current');
                }
            }
        });
    }

    private persistentTabs(fragment: DocumentFragment): HTMLElement | null {
        const tabs = this.tabs;
        if (tabs === null || !tabs.nav.isConnected) {
            return null;
        }
        const set = tabs.nav.dataset['tabs'];
        const incoming = fragment.querySelector(`.tabs[data-tabs="${set ?? ''}"]`);
        if (!(incoming instanceof HTMLElement) || set === undefined) {
            return null;
        }
        const hrefs = (nav: Element): string => this.tabItems(nav)
            .map((link) => link.getAttribute('href') ?? '')
            .join('\n');
        if (hrefs(incoming) !== hrefs(tabs.nav)) {
            return null;
        }
        return incoming;
    }

    private async visit(visit: Visit): Promise<void> {
        const id = ++this.navId;
        this.pendingController?.abort();
        const controller = new AbortController();
        this.pendingController = controller;
        const returnSection = this.shell?.section ?? 'new';
        const predicted = visit.request.method === 'POST' ? null : sectionOf(visit.url.pathname);
        if (predicted !== null && this.shell !== null && (phoneLayout() || this.headDom === (visit.url.pathname === '/' ? 'full' : 'compact'))) {
            this.glideBox(predicted);
        }
        this.options.doc.dispatchEvent(new CustomEvent('doxland:leaving'));
        if (visit.source instanceof HTMLAnchorElement && visit.source.closest('.tabs[data-tabs]') !== null) {
            this.glideTab(visit.source);
        }
        if (visit.history !== 'pop') {
            this.saveScrollNow();
        }
        if (!(await this.mayLeave(visit.source))) {
            if (id === this.navId) {
                this.glideBox(returnSection);
                this.restoreTabs();
            }
            return;
        }
        if (id !== this.navId) {
            return;
        }
        const main = this.main();
        main?.setAttribute('aria-busy', 'true');
        this.setState('pending');
        this.progress.start();
        if (this.loadingTimer !== null) {
            clearTimeout(this.loadingTimer);
        }
        this.loadingTimer = setTimeout(() => {
            if (id === this.navId && this.state === 'pending') {
                this.announcer.say(t('navLoading'));
            }
        }, LOADING_ANNOUNCE_MS);
        if (visit.request.method === 'POST') {
            setSubmitting(true);
        }
        const answer = await this.answerFor(visit, controller.signal).finally(() => {
            setSubmitting(false);
        });
        if (id !== this.navId) {
            return;
        }
        await yieldTask();
        if (id !== this.navId) {
            return;
        }
        if (answer.kind === 'envelope' && answer.envelope.status === 419 && visit.request.method === 'POST' && visit.form !== null && visit.request.body !== null) {
            await this.retryWithToken(id, visit, controller.signal);
            return;
        }
        await this.settleAnswer(id, visit, answer, returnSection);
    }

    private async answerFor(visit: Visit, signal: AbortSignal): Promise<Answer> {
        if (visit.request.method === 'GET' && visit.request.query === '') {
            if (visit.history === 'pop') {
                const text = this.cache.get(this.cacheParts(visit.url.pathname));
                const envelope = text === null ? null : parseEnvelope(text);
                if (text !== null && envelope !== null) {
                    return { kind: 'envelope', envelope, text, redirected: false };
                }
            } else {
                const prefetched = this.prefetcher?.take(visit.url.pathname) ?? null;
                if (prefetched !== null) {
                    const answer = await prefetched;
                    if (answer.kind === 'envelope') {
                        return answer;
                    }
                }
            }
        }
        return await exchange(this.options.fetcher, visit.request, location.origin, signal);
    }

    private async retryWithToken(id: number, visit: Visit, signal: AbortSignal): Promise<void> {
        const formPath = visit.request.path;
        const fresh = await exchange(this.options.fetcher, this.request('GET', location.pathname, '', 'navigate', null), location.origin, signal);
        if (id !== this.navId) {
            return;
        }
        const shell = this.shell;
        const same = fresh.kind === 'envelope' && fresh.envelope.status === 200 && shell !== null && mismatch(shell, fresh.envelope) === null;
        const fragment = same ? parseMain(fresh.envelope.main, this.options.doc, location.origin) : null;
        const token = fragment === null ? null : freshToken(fragment, formPath);
        if (token === null || visit.request.body === null) {
            this.fullLoad(new URL(location.href), true);
            return;
        }
        const again = await exchange(this.options.fetcher, { ...visit.request, body: withToken(visit.request.body, token) }, location.origin, signal);
        if (id !== this.navId) {
            return;
        }
        if (again.kind === 'envelope' && again.envelope.status === 419) {
            this.fullLoad(new URL(location.href), true);
            return;
        }
        await this.settleAnswer(id, visit, again, this.shell?.section ?? 'new');
    }

    private async settleAnswer(id: number, visit: Visit, answer: Answer, returnSection: Section): Promise<void> {
        if (answer.kind === 'aborted') {
            return;
        }
        if (answer.kind !== 'envelope') {
            if (visit.request.method === 'POST') {
                if (answer.kind === 'full' && answer.url !== null) {
                    this.fullLoad(new URL(answer.url, location.origin), false);
                    return;
                }
                this.fail(visit, answer.kind === 'offline' ? 'navOffline' : 'navFailed', returnSection);
                return;
            }
            this.fullLoad(answer.kind === 'full' && answer.url !== null ? new URL(answer.url + visit.url.hash, location.origin) : visit.url, visit.history === 'pop');
            return;
        }
        const envelope = answer.envelope;
        const shell = this.shell;
        const target = new URL(envelope.url + (visit.request.method === 'POST' && !answer.redirected ? location.hash : visit.url.hash), location.origin);
        if (
            shell === null ||
            mismatch(shell, envelope) !== null ||
            envelope.page.modules.some((name) => this.options.loader?.knows(name) !== true) ||
            (envelope.shell.head !== this.headDom && headTemplate(this.options.doc, envelope.shell.head) === null)
        ) {
            this.fullLoad(target, visit.history === 'pop');
            return;
        }
        const fragment = answer.fragment?.() ?? parseMain(envelope.main, this.options.doc, location.origin);
        if (fragment === null) {
            this.fullLoad(target, visit.history === 'pop');
            return;
        }
        await yieldTask();
        if (id !== this.navId) {
            return;
        }
        let inits: PageInit[];
        try {
            inits = await Promise.all(envelope.page.modules.map((name) => this.loadModule(name)));
        } catch {
            this.fullLoad(target, visit.history === 'pop');
            return;
        }
        if (id !== this.navId) {
            return;
        }
        if (visit.request.purpose === 'navigate' && visit.request.method === 'GET' && visit.request.query === '' && envelope.status === 200) {
            this.cache.put(this.cacheParts(envelope.url), answer.text, envelope);
        }
        await this.transitions.settle();
        if (id !== this.navId) {
            return;
        }
        const formRender = visit.request.method === 'POST' && !answer.redirected;
        await this.swapTo(id, visit, envelope, fragment, inits, target, formRender);
    }

    private loadModule(name: string): Promise<PageInit> {
        const loader = this.options.loader;
        if (loader === null) {
            return Promise.reject(new Error('no page table'));
        }
        return loader.page(name);
    }

    private fail(visit: Visit, key: 'navFailed' | 'navOffline', returnSection: Section): void {
        this.finishPending();
        this.glideBox(returnSection);
        this.restoreTabs();
        toast(t(key), 'error');
        if (visit.form !== null) {
            visit.form.dispatchEvent(new CustomEvent('doxland:form-failed', { bubbles: true }));
        }
    }

    private restoreTabs(): void {
        const tabs = this.tabs;
        if (tabs === null) {
            return;
        }
        const current = this.tabCurrent(tabs.nav);
        const moving = tabs.glide.current();
        if (current !== null && moving !== null && moving !== current) {
            const from = moving;
            void tabs.glide.glide(from, current, () => undefined);
        }
    }

    private finishPending(): void {
        if (this.loadingTimer !== null) {
            clearTimeout(this.loadingTimer);
            this.loadingTimer = null;
        }
        this.progress.done();
        this.main()?.removeAttribute('aria-busy');
        this.setState('idle');
    }

    private fullLoad(url: URL, replace: boolean): void {
        this.destroyRunning();
        this.lifetime.abort();
        this.setState('off');
        if (replace) {
            location.replace(url.href);
        } else {
            location.assign(url.href);
        }
    }

    private async mayLeave(source: Element | null): Promise<boolean> {
        const staying = this.running.some((module) => {
            try {
                return module.handle?.leaving?.() === 'stay';
            } catch {
                return false;
            }
        });
        if (!staying) {
            return true;
        }
        const dialog = await pinned('dialog', () => import('../lib/dialog'));
        return await dialog.confirmDialog(this.options.doc, t('navLeave'), t('navLeaveYes'), t('navStay'), source);
    }

    private destroyRunning(): void {
        const running = this.running;
        this.running = [];
        for (const module of running) {
            module.controller.abort();
            try {
                module.handle?.destroy();
            } catch {
                continue;
            }
        }
        forgetLink();
    }

    private context(main: HTMLElement, controller: AbortController, pageClass: PageClass): PageContext {
        return {
            root: main,
            signal: controller.signal,
            me: this.options.me,
            prefs: this.options.prefs,
            pageClass,
            navigate: (path, options) => {
                this.navigate(path, options);
            },
            announce: (text) => {
                this.announcer.say(text);
            },
            submit: (form, submitter) => {
                this.submit(form, submitter);
            },
        };
    }

    private async initModules(names: readonly string[], main: HTMLElement, loaded: boolean, inits: readonly PageInit[] = []): Promise<void> {
        const pageClass = this.pageClass;
        const modules: Running[] = names.map((name) => ({ name, controller: new AbortController(), handle: null }));
        this.running = modules;
        try {
            const resolved = loaded ? inits : await Promise.all(names.map((name) => this.loadModule(name)));
            const handles = await Promise.all(
                modules.map(async (module, index) => {
                    const init = resolved[index];
                    if (init === undefined || module.controller.signal.aborted) {
                        return null;
                    }
                    const handle = await init(this.context(main, module.controller, pageClass));
                    module.handle = handle;
                    if (module.controller.signal.aborted) {
                        handle.destroy();
                    }
                    return handle;
                }),
            );
            if (handles.includes(null) && modules.some((module) => !module.controller.signal.aborted)) {
                throw new Error('page module missing');
            }
        } catch {
            if (this.running === modules) {
                this.fullLoad(new URL(location.href), true);
            }
        }
    }

    private async swapTo(id: number, visit: Visit, envelope: Envelope, fragment: DocumentFragment, inits: readonly PageInit[], target: URL, formRender: boolean): Promise<void> {
        const doc = this.options.doc;
        const main = this.main();
        const shell = this.shell;
        if (main === null || shell === null) {
            this.fullLoad(target, visit.history === 'pop');
            return;
        }
        const incomingTabs = this.persistentTabs(fragment);
        const keepTabs = incomingTabs === null ? null : (this.tabs?.nav ?? null);
        const headChange = !phoneLayout() && envelope.shell.head !== this.headDom;
        const direction: Direction = visit.history === 'pop' ? ((visit.entry?.i ?? 0) < this.entry.i ? 'back' : 'forward') : visit.history === 'replace' ? 'same' : 'forward';
        const scrollFrom = scrollY;
        const restore = visit.history === 'pop' && visit.entry !== null ? loadScroll(visit.entry.k) : null;
        const hashTarget = (): HTMLElement | null => {
            if (!ID_HASH.test(target.hash)) {
                return null;
            }
            const node = doc.getElementById(target.hash.slice(1));
            return node instanceof HTMLElement && main.contains(node) ? node : null;
        };
        const keep = visit.keepScroll || formRender;
        const scrollTo = (): number => {
            if (keep) {
                return scrollFrom;
            }
            if (restore !== null) {
                return restore.y;
            }
            const anchor = hashTarget();
            return anchor === null ? 0 : anchor.getBoundingClientRect().top + scrollY;
        };
        const themeChange = envelope.shell.theme !== shell.theme;
        const previousClass = this.pageClass;
        this.setState('swapping');
        if (headChange) {
            this.box?.stop();
        }
        let tabTarget: HTMLAnchorElement | null = null;
        let rebuilt = false;
        let held: HeldErrors = { nodes: [], summary: null };
        const swap = (): void => {
            this.destroyRunning();
            if (PROTECTED.has(previousClass)) {
                scrubLinks(main);
                main.replaceChildren();
            }
            if (incomingTabs !== null && keepTabs !== null) {
                tabTarget = this.tabItems(keepTabs)[this.tabItems(incomingTabs).findIndex((link) => link.getAttribute('aria-current') === 'page')] ?? null;
                incomingTabs.replaceWith(keepTabs);
            }
            main.toggleAttribute('data-cv', !formRender && (visit.history === 'push' || (restore !== null && restore.y === 0)));
            main.replaceChildren(fragment);
            main.dataset['modules'] = envelope.page.modules.join(',');
            main.dataset['class'] = envelope.page.class;
            this.path = envelope.url;
            if (envelope.page.tabs === null) {
                delete main.dataset['tabs'];
            } else {
                main.dataset['tabs'] = envelope.page.tabs;
            }
            main.removeAttribute('aria-busy');
            shell.head = envelope.shell.head;
            if (headChange && rebuildHeader(doc, envelope.shell.head)) {
                this.headDom = envelope.shell.head;
                this.box?.release();
                this.box = this.boxFor();
                rebuilt = true;
            }
            this.record(visit, target);
            applyShell(doc, shell, envelope);
            if (this.box === null) {
                this.setBox(shell.section);
                this.boxTarget = shell.section;
            } else if (rebuilt) {
                this.setBox(this.boxTarget);
            }
            window.scrollTo(keep ? scrollX : (restore?.x ?? 0), scrollTo());
            this.pageClass = envelope.page.class;
            this.bindTabs(main);
            if (formRender) {
                held = holdErrors(main);
            }
            const wanted = formRender ? (formFocus(main) ?? focusTarget(main, envelope.page.focus)) : tabTarget !== null && keepTabs !== null ? tabTarget : focusTarget(main, envelope.page.focus);
            moveFocus(wanted.hidden ? main : wanted);
            releaseErrors(held, readMotion().in, moveFocus);
        };
        let started = false;
        const after = (): void => {
            if (started || this.state === 'off') {
                return;
            }
            started = true;
            refresh();
            doc.dispatchEvent(new CustomEvent('doxland:navigated', { detail: { root: main, url: envelope.url, status: envelope.status } }));
            void this.initModules(envelope.page.modules, main, true, inits);
        };
        this.progress.done();
        const calm = !this.progress.moving() && this.box?.gliding() !== true && this.tabs?.glide.gliding() !== true;
        const ready = (): void => {
            if (rebuilt && this.state !== 'off') {
                this.glideBox(shell.section);
            }
        };
        await this.transitions.run({ direction, form: formRender, headChange, themeChange, tabs: keepTabs, scrollFrom, scrollTo, calm, swap, after, ready });
        after();
        if (this.state === 'off') {
            return;
        }
        if (!rebuilt) {
            this.glideBox(shell.section);
        }
        this.settleModules();
        if (tabTarget !== null) {
            this.glideTab(tabTarget);
        }
        this.announcer.say(t('navLoaded', { title: envelope.title }));
        if (id === this.navId) {
            this.finishPending();
            this.saveScrollNow();
        }
    }

    private settleModules(): void {
        const running = this.running;
        idle(() => {
            if (this.running !== running) {
                return;
            }
            for (const module of running) {
                try {
                    module.handle?.settled?.();
                } catch {
                    continue;
                }
            }
        });
    }

    private boxFor(): InkGlide | null {
        const nav = this.options.doc.querySelector('header.site-head nav.nav-main');
        if (!(nav instanceof HTMLElement)) {
            return null;
        }
        const glide = new InkGlide(nav, 'nav-ink');
        idle(() => {
            if (this.box === glide && nav.isConnected) {
                glide.prepare();
            }
        });
        return glide;
    }

    private record(visit: Visit, target: URL): void {
        if (visit.history === 'pop' && visit.entry !== null) {
            this.entry = visit.entry;
            return;
        }
        if (visit.history === 'replace') {
            this.entry = { dx: 1, k: this.entry.k, i: this.entry.i };
            history.replaceState(this.entry, '', target.href);
            return;
        }
        this.entry = { dx: 1, k: newKey(), i: Math.min(this.entry.i + 1, MAX_INDEX) };
        if (overlayEntry(history.state)) {
            history.replaceState(this.entry, '', target.href);
            return;
        }
        history.pushState(this.entry, '', target.href);
    }
}
