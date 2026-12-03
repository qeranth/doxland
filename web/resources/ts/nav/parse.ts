const POLICY_NAME = 'doxland-nav';

export const ELEMENTS: ReadonlySet<string> = new Set([
    'a',
    'abbr',
    'article',
    'aside',
    'b',
    'bdi',
    'bdo',
    'blockquote',
    'br',
    'button',
    'caption',
    'code',
    'col',
    'colgroup',
    'data',
    'datalist',
    'dd',
    'del',
    'details',
    'dfn',
    'div',
    'dl',
    'dt',
    'em',
    'fieldset',
    'figcaption',
    'figure',
    'footer',
    'form',
    'h1',
    'h2',
    'h3',
    'h4',
    'h5',
    'h6',
    'header',
    'hr',
    'i',
    'img',
    'input',
    'ins',
    'kbd',
    'label',
    'legend',
    'li',
    'mark',
    'nav',
    'noscript',
    'ol',
    'optgroup',
    'option',
    'output',
    'p',
    'pre',
    'q',
    's',
    'samp',
    'script',
    'section',
    'select',
    'small',
    'span',
    'strong',
    'sub',
    'summary',
    'sup',
    'table',
    'tbody',
    'td',
    'textarea',
    'tfoot',
    'th',
    'thead',
    'time',
    'tr',
    'u',
    'ul',
    'var',
    'wbr',
]);

export const ISLANDS: ReadonlySet<string> = new Set([
    'doxland-crew-key',
    'doxland-dm-evidence',
    'doxland-e2e-comment',
    'doxland-e2e-comments',
    'doxland-e2e-envelope',
    'doxland-e2e-envelope-a',
    'doxland-e2e-envelope-b',
    'doxland-e2e-fork-envelope',
    'doxland-e2e-history',
    'doxland-group-words',
    'doxland-keyring',
    'doxland-lang-names',
    'doxland-mention-names',
    'doxland-passkey-options',
    'doxland-photos',
    'doxland-stepup-options',
    'doxland-vault',
]);

const SHELL_IDS: ReadonlySet<string> = new Set(['main', 'toasts', 'nav-status', 'doxland-i18n', 'doxland-me', 'doxland-prefs']);
const URL_ATTRIBUTES: ReadonlySet<string> = new Set(['href', 'src', 'action', 'formaction', 'poster', 'cite', 'data', 'background', 'ping', 'xlink:href', 'longdesc', 'manifest', 'itemtype']);
const FORBIDDEN_ATTRIBUTES: ReadonlySet<string> = new Set(['style', 'nonce', 'srcdoc', 'is']);
const STRIPPED = /[\u0000- \u007f]/g;
const DANGEROUS_SCHEME = /^(?:javascript|data|vbscript):/;

interface HtmlPolicy {
    createHTML(input: string): unknown;
}

let policy: HtmlPolicy | null = null;
let attempted = false;
let usable = false;
let pending: string | null = null;
let refused = 0;

function policyFactory(): { createPolicy(name: string, rules: { createHTML(input: string): string }): unknown } | null {
    const candidate: unknown = Reflect.get(globalThis, 'trustedTypes');
    if (typeof candidate !== 'object' || candidate === null) {
        return null;
    }
    const create: unknown = Reflect.get(candidate, 'createPolicy');
    if (typeof create !== 'function') {
        return null;
    }
    return { createPolicy: (name, rules) => Reflect.apply(create, candidate, [name, rules]) };
}

export function installNavPolicy(): boolean {
    if (attempted) {
        return usable;
    }
    attempted = true;
    const factory = policyFactory();
    if (factory === null) {
        usable = true;
        return usable;
    }
    try {
        const created = factory.createPolicy(POLICY_NAME, {
            createHTML: (input: string): string => {
                if (pending === null || input !== pending) {
                    throw new TypeError('fragment rejected');
                }
                return input;
            },
        });
        const createHTML: unknown = typeof created === 'object' && created !== null ? Reflect.get(created, 'createHTML') : undefined;
        if (typeof createHTML !== 'function') {
            return usable;
        }
        policy = { createHTML: (input) => Reflect.apply(createHTML, created, [input]) };
        usable = true;
    } catch {
        policy = null;
    }
    return usable;
}

export function refusals(): number {
    return refused;
}

export function dangerousUrl(value: string): boolean {
    return DANGEROUS_SCHEME.test(value.replace(STRIPPED, '').toLowerCase());
}

function sameOrigin(value: string, origin: string): boolean {
    if (value.trim() === '') {
        return true;
    }
    try {
        return new URL(value, origin).origin === origin;
    } catch {
        return false;
    }
}

function attributeAllowed(element: Element, name: string, value: string, origin: string): boolean {
    if (name.startsWith('on') || FORBIDDEN_ATTRIBUTES.has(name)) {
        return false;
    }
    if (name === 'srcset' || name === 'imagesrcset') {
        return value.split(',').every((candidate) => !dangerousUrl(candidate.trim().split(/\s+/)[0] ?? ''));
    }
    if (URL_ATTRIBUTES.has(name) && dangerousUrl(value)) {
        return false;
    }
    if ((name === 'action' && element.localName === 'form') || name === 'formaction') {
        return sameOrigin(value, origin);
    }
    if (name === 'id' && SHELL_IDS.has(value)) {
        return false;
    }
    return true;
}

function elementAllowed(element: Element, origin: string): boolean {
    if (element.namespaceURI !== 'http://www.w3.org/1999/xhtml' || !ELEMENTS.has(element.localName)) {
        return false;
    }
    if (element.localName === 'script' && (element.getAttribute('type') !== 'application/json' || !ISLANDS.has(element.id) || element.hasAttribute('src'))) {
        return false;
    }
    for (const attribute of Array.from(element.attributes)) {
        if (!attributeAllowed(element, attribute.name.toLowerCase(), attribute.value, origin)) {
            return false;
        }
    }
    return true;
}

export function inspect(roots: readonly Node[], origin: string): boolean {
    for (const root of roots) {
        if (root.nodeType === Node.COMMENT_NODE || root.nodeType === Node.TEXT_NODE) {
            continue;
        }
        if (!(root instanceof Element) || !elementAllowed(root, origin)) {
            return false;
        }
        for (const element of Array.from(root.querySelectorAll('*'))) {
            if (!elementAllowed(element, origin)) {
                return false;
            }
        }
    }
    return true;
}

function parseInert(markup: string): Document | null {
    pending = markup;
    try {
        const html = policy === null ? markup : policy.createHTML(markup);
        return Reflect.apply(DOMParser.prototype.parseFromString, new DOMParser(), [html, 'text/html']) as Document;
    } catch {
        return null;
    } finally {
        pending = null;
    }
}

export function parseMain(markup: string, target: Document, origin: string): DocumentFragment | null {
    if (!usable) {
        refused += 1;
        return null;
    }
    const inert = parseInert(markup);
    if (inert === null) {
        refused += 1;
        return null;
    }
    const roots = [...Array.from(inert.head.childNodes), ...Array.from(inert.body.childNodes)];
    if (!inspect(roots, origin)) {
        refused += 1;
        return null;
    }
    const fragment = target.createDocumentFragment();
    for (const node of roots) {
        if (node.nodeType !== Node.COMMENT_NODE) {
            fragment.append(target.adoptNode(node));
        }
    }
    return fragment;
}
