import { bindCopyButtons } from '../lib/clipboard';
import { bindDisclosures } from '../lib/disclose';
import { bindCards } from '../lib/form-motion';
import { queryAll } from '../lib/dom';
import { bindDraftClearing } from '../lib/draft';
import { watchEggs } from '../lib/egg-watch';
import { bindConfirm, bindKeepFragment } from '../lib/enhance';
import { browserFetch } from '../lib/http';
import { bindInboxCount } from '../lib/inbox';
import { readMe, readPrefs, type Me, type Prefs } from '../lib/islands';
import { bindJumps } from '../lib/jump';
import { bindKeyringCleanup } from '../lib/keyring-cleanup';
import { bindKeys } from '../lib/keys';
import { bindMenus } from '../lib/menu';
import { watchNames } from '../lib/names';
import { bindPrefForms, loadPrefs, shortcutsOn } from '../lib/prefs';
import { bindPress } from '../lib/press';
import { bindRemainingCounters } from '../lib/remaining';
import { bindScrollCues } from '../lib/scroll-cue';
import { bindTooltips } from '../lib/tooltip';
import { installPolicy } from '../lib/trusted-types';
import { bindWhen } from '../lib/when';
import { Engine } from '../nav/engine';
import { PinnedLoader, parsePageTable, pinned, setLoader } from '../nav/pages';
import { installNavPolicy } from '../nav/parse';
import { setPageHost, type PageContext, type PageHandle, type PageInit } from '../nav/registry';

export interface ShellHost {
    readonly me: Me | null;
    navigate(path: string): void;
    reload(): void;
}

const terminalTriggers = new WeakSet<Element>();
const bannerRoots = new WeakSet<Element>();

function standaloneHost(me: Me | null, prefs: Prefs): void {
    const main = document.getElementById('main');
    const wanted = new Set(
        (main?.dataset['modules'] ?? '')
            .split(',')
            .map((name) => name.trim())
            .filter((name) => name !== ''),
    );
    setPageHost({
        defined: (name: string, init: PageInit) => {
            if (!(main instanceof HTMLElement) || !wanted.has(name)) {
                return;
            }
            let controller = new AbortController();
            let handle: PageHandle | null = null;
            const context = (signal: AbortSignal): PageContext => ({
                root: main,
                signal,
                me,
                prefs,
                pageClass: main.dataset['class'] === 'public' || main.dataset['class'] === 'private' || main.dataset['class'] === 'secret' ? main.dataset['class'] : 'protected',
                navigate: (path) => {
                    location.assign(path);
                },
                announce: () => undefined,
                submit: (form, submitter) => {
                    form.requestSubmit(submitter);
                },
            });
            const run = (): void => {
                void Promise.resolve(init(context(controller.signal))).then(
                    (made) => {
                        handle = made;
                    },
                    () => undefined,
                );
            };
            addEventListener('pagehide', () => {
                controller.abort();
                handle?.destroy();
                handle = null;
            });
            addEventListener('pageshow', (event) => {
                if (event.persisted && handle === null) {
                    controller = new AbortController();
                    run();
                }
            });
            run();
        },
    });
}

function bindRoot(root: ParentNode, host: ShellHost, signal: AbortSignal): void {
    bindKeepFragment(root);
    bindCopyButtons(root);
    bindConfirm(root);
    bindDraftClearing(root);
    bindRemainingCounters(root, 'textarea[data-remaining][maxlength]');
    bindScrollCues(root);
    bindMenus(document);
    bindTooltips(document);
    bindPrefForms(document);
    watchNames(root);
    if (root.querySelector('form[data-pow-scope]') !== null) {
        void pinned('pow-form', () => import('../lib/pow-form')).then((module) => {
            if (!signal.aborted) {
                module.bindPowForms(root, undefined, signal);
            }
        });
    }
    if (root.querySelector('select[data-style-preview]') !== null) {
        void pinned('style-preview', () => import('../lib/style-preview')).then((module) => {
            module.bindStylePreview(root);
        });
    }
    if (document.querySelector('form[data-code-prefs]') !== null) {
        void pinned('code-prefs', () => import('../lib/code-prefs')).then((module) => {
            module.bindCodePrefs(document);
        });
    }
    if (root.querySelector('[data-swap]') !== null) {
        void pinned('swap', () => import('../lib/swap')).then((module) => {
            module.bindSwaps(document);
        });
    }
    for (const trigger of queryAll(root, '[data-terminal-open]', HTMLElement)) {
        if (terminalTriggers.has(trigger)) {
            continue;
        }
        terminalTriggers.add(trigger);
        trigger.addEventListener('click', (event) => {
            event.preventDefault();
            openTerminal(host);
        });
    }
    const banner = queryAll(root, '[data-banner-tool], button[data-banner-insert]', HTMLElement).filter((node) => !bannerRoots.has(node));
    if (banner.length > 0) {
        for (const node of banner) {
            bannerRoots.add(node);
        }
        void pinned('banner-tool', () => import('../lib/banner-tool')).then((tool) => {
            tool.bindBannerTools(document, (path) => {
                host.navigate(path);
            });
        });
    }
}

function openTerminal(host: ShellHost): void {
    void pinned('terminal', () => import('../lib/terminal')).then((terminal) => {
        terminal.openTerminal({
            doc: document,
            me: host.me,
            fetcher: browserFetch,
            navigate: (path) => {
                host.navigate(path);
            },
            reload: () => {
                host.reload();
            },
            random: Math.random,
        });
    });
}

export function boot(tableSource: string): void {
    installPolicy();
    const navPolicy = document.documentElement.dataset['nav'] === 'off' && installNavPolicy();
    loadPrefs();
    const me = readMe();
    const prefs = readPrefs();
    const table = parsePageTable(tableSource);
    const loader = table === null ? null : new PinnedLoader(table, document);
    if (loader !== null) {
        setLoader(loader);
    }
    const engine = navPolicy ? new Engine({ doc: document, loader, fetcher: browserFetch, me, prefs }) : null;
    let running: Engine | null = null;
    void (engine === null ? Promise.resolve(false) : engine.start().catch(() => false)).then((started) => {
        if (started) {
            running = engine;
        } else {
            standaloneHost(me, prefs);
        }
    });
    const host: ShellHost = {
        me,
        navigate: (path) => {
            if (running === null) {
                location.assign(path);
            } else {
                running.navigate(path);
            }
        },
        reload: () => {
            if (running === null) {
                location.reload();
            } else {
                running.reload();
            }
        },
    };
    let scope = new AbortController();
    const hoverPreviews = typeof matchMedia === 'function' && matchMedia('(hover: hover) and (pointer: fine)').matches;
    const peeker = (): Promise<{ show(link: HTMLAnchorElement): void }> => pinned('peek', () => import('../lib/peek')).then((peek) => peek.createPeeker(document));
    let peek: Promise<{ show(link: HTMLAnchorElement): void }> | null = null;
    const wantPeek = (root: ParentNode): void => {
        if (peek === null && hoverPreviews && root.querySelector('a[data-peek]') !== null) {
            peek = peeker();
        }
    };
    bindDisclosures(document);
    bindCards(document);
    bindJumps(document);
    bindPress(document);
    bindKeyringCleanup(document);
    bindInboxCount(document);
    bindWhen(document);
    watchEggs(document, () => pinned('eggs', () => import('../lib/eggs')));
    bindRoot(document, host, scope.signal);
    wantPeek(document);
    document.addEventListener('doxland:navigated', (event) => {
        const detail: unknown = event instanceof CustomEvent ? event.detail : null;
        const root: unknown = typeof detail === 'object' && detail !== null ? Reflect.get(detail, 'root') : null;
        if (!(root instanceof HTMLElement)) {
            return;
        }
        scope.abort();
        scope = new AbortController();
        bindRoot(root, host, scope.signal);
        bindWhen(document);
        wantPeek(root);
    });
    bindKeys(document, {
        me,
        shortcuts: shortcutsOn,
        navigate: (path) => {
            host.navigate(path);
        },
        openTerminal: () => {
            openTerminal(host);
        },
        openHelp: () => {
            void pinned('keys-help', () => import('../lib/keys-help')).then((help) => {
                help.openKeysHelp(document, me);
            });
        },
        preview: (link) => {
            peek ??= peeker();
            void peek.then((made) => {
                made.show(link);
            });
        },
    });
    if (me !== null) {
        const signedIn = me;
        void pinned('keeper', () => import('./keeper')).then((keeper) => {
            keeper.startKeeper(document, signedIn);
        });
    }
}
