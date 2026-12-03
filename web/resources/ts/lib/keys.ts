import KEYBOARD from '../../data/keyboard.json';
import { defaultSubmitter, queryAll } from './dom';
import type { Me } from './islands';
import { openMenu, openMenus } from './menu';
import { hideTooltip } from './tooltip';

export const ACTIONS = [
    'help',
    'search',
    'new',
    'terminal',
    'go_home',
    'go_browse',
    'go_trending',
    'go_best',
    'go_following',
    'go_inbox',
    'go_pastes',
    'go_settings',
    'go_moderation',
    'close',
    'next_item',
    'prev_item',
    'open_item',
    'preview_item',
    'next_paste',
    'copy',
    'share',
    'menu',
    'raw',
    'edit',
    'code_view',
    'react',
    'submit',
] as const;

export const SCOPES = ['everywhere', 'signed_in', 'staff', 'list', 'paste', 'paste_signed_in', 'form'] as const;

export type Action = (typeof ACTIONS)[number];
export type Scope = (typeof SCOPES)[number];

export interface Binding {
    readonly keys: readonly (readonly string[])[];
    readonly scope: Scope;
    readonly action: Action;
}

export interface KeyHost {
    readonly me: Me | null;
    readonly shortcuts: () => boolean;
    readonly navigate: (path: string) => void;
    readonly openTerminal: () => void;
    readonly openHelp: () => void;
    readonly preview: (link: HTMLAnchorElement) => void;
}

const SEQUENCE_MS = 1500;
const KEY_NAME = /^(?:[!-~]|Escape|Enter|Ctrl\+Enter|Meta\+Enter)$/;
const ITEMS = 'main ol.plist > li, main table.paste-list > tbody > tr, main article.comment';
const FIELDS = 'input, textarea, select, [contenteditable]:not([contenteditable="false"])';
const RAW_PATH = /^\/raw\/[0-9A-Za-z]{12}$/;
const EDIT_PATH = /^\/p\/[0-9A-Za-z]{12}\/edit$/;
const VIEW_PATH = /^\/p\/[0-9A-Za-z]{12}(?:\/as\/(?:code|text))?$/;
const GO: Partial<Record<Action, string>> = {
    new: '/new',
    go_home: '/',
    go_browse: '/browse',
    go_trending: '/trending',
    go_best: '/best',
    go_following: '/following',
    go_inbox: '/inbox',
    go_pastes: '/account/pastes',
    go_settings: '/account',
    go_moderation: '/admin',
};

function isAction(value: unknown): value is Action {
    return typeof value === 'string' && (ACTIONS as readonly string[]).includes(value);
}

function isScope(value: unknown): value is Scope {
    return typeof value === 'string' && (SCOPES as readonly string[]).includes(value);
}

function isSequence(value: unknown): value is string[] {
    return Array.isArray(value) && value.length >= 1 && value.length <= 2 && value.every((key) => typeof key === 'string' && KEY_NAME.test(key));
}

export function parseKeymap(data: unknown): Binding[] {
    if (typeof data !== 'object' || data === null || Reflect.get(data, 'version') !== 1) {
        return [];
    }
    const rows: unknown = Reflect.get(data, 'rows');
    if (!Array.isArray(rows)) {
        return [];
    }
    const out: Binding[] = [];
    for (const row of rows) {
        if (typeof row !== 'object' || row === null) {
            continue;
        }
        const keys: unknown = Reflect.get(row, 'keys');
        const scope: unknown = Reflect.get(row, 'scope');
        const action: unknown = Reflect.get(row, 'action');
        if (Array.isArray(keys) && keys.length >= 1 && keys.every(isSequence) && isScope(scope) && isAction(action)) {
            out.push({ keys, scope, action });
        }
    }
    return out;
}

export const KEYMAP: readonly Binding[] = parseKeymap(KEYBOARD);

function inField(target: EventTarget | null): boolean {
    return target instanceof Element && target.closest(FIELDS) !== null;
}

function busy(doc: Document): boolean {
    return openMenus(doc).length > 0 || doc.querySelector('dialog[open]') !== null;
}

function visibleItems(doc: Document): HTMLElement[] {
    return queryAll(doc, ITEMS, HTMLElement).filter((item) => !item.hidden && item.closest('[hidden]') === null && item.checkVisibility() && itemLink(item) !== null);
}

function itemLink(item: HTMLElement): HTMLAnchorElement | null {
    const link = item.querySelector('a[href]');
    return link instanceof HTMLAnchorElement ? link : null;
}

function currentItem(doc: Document): HTMLElement | null {
    const active = doc.activeElement;
    return active instanceof Element ? visibleItems(doc).find((item) => item.contains(active)) ?? null : null;
}

function stepItem(doc: Document, delta: 1 | -1): boolean {
    const items = visibleItems(doc);
    if (items.length === 0) {
        return false;
    }
    const current = currentItem(doc);
    const index = current === null ? (delta === 1 ? 0 : items.length - 1) : Math.min(items.length - 1, Math.max(0, items.indexOf(current) + delta));
    const item = items[index];
    if (item === undefined) {
        return false;
    }
    const target = itemLink(item) ?? item;
    if (target === item && !item.hasAttribute('tabindex')) {
        item.tabIndex = -1;
    }
    target.focus();
    target.scrollIntoView({ block: 'nearest' });
    return true;
}

function actionLink(doc: Document, pattern: RegExp): HTMLAnchorElement | null {
    for (const link of queryAll(doc, 'main .actions a[href]', HTMLAnchorElement)) {
        if (pattern.test(link.getAttribute('href') ?? '')) {
            return link;
        }
    }
    return null;
}

export function allowedFor(scope: Scope, me: Me | null): boolean {
    switch (scope) {
        case 'signed_in':
        case 'paste_signed_in':
            return me !== null;
        case 'staff':
            return me?.staff === true;
        default:
            return true;
    }
}

function scopeApplies(scope: Scope, doc: Document, host: KeyHost): boolean {
    const paste = doc.getElementById('paste-title') !== null;
    switch (scope) {
        case 'everywhere':
        case 'form':
            return true;
        case 'signed_in':
            return host.me !== null;
        case 'staff':
            return host.me?.staff === true;
        case 'list':
            return visibleItems(doc).length > 0;
        case 'paste':
            return paste;
        case 'paste_signed_in':
            return paste && host.me !== null;
    }
}

function click(node: Element | null): boolean {
    if (!(node instanceof HTMLElement)) {
        return false;
    }
    node.click();
    return true;
}

function follow(host: KeyHost, link: HTMLAnchorElement | null): boolean {
    const href = link?.getAttribute('href') ?? null;
    if (href === null || !href.startsWith('/') || href.startsWith('//')) {
        return false;
    }
    host.navigate(href);
    return true;
}

function focusSearch(doc: Document, host: KeyHost): boolean {
    const box = doc.querySelector('main input[type=search], header input[type=search]');
    if (box instanceof HTMLInputElement && !box.disabled) {
        box.focus();
        box.select();
        return true;
    }
    host.navigate('/search');
    return true;
}

function submitFrom(target: EventTarget | null): boolean {
    if (!(target instanceof HTMLTextAreaElement) || target.form === null || target.readOnly || target.disabled) {
        return false;
    }
    const submitter = defaultSubmitter(target.form);
    if (submitter === null) {
        return false;
    }
    submitter.click();
    return true;
}

export function runAction(action: Action, doc: Document, host: KeyHost, target: EventTarget | null, key = ''): boolean {
    const path = GO[action];
    if (path !== undefined) {
        host.navigate(path);
        return true;
    }
    switch (action) {
        case 'help':
            host.openHelp();
            return true;
        case 'search':
            return focusSearch(doc, host);
        case 'terminal':
            host.openTerminal();
            return true;
        case 'close':
            return hideTooltip();
        case 'next_item':
            return stepItem(doc, 1);
        case 'prev_item':
            return stepItem(doc, -1);
        case 'open_item': {
            const item = currentItem(doc);
            const active = doc.activeElement;
            if (item === null) {
                return false;
            }
            if (active === item) {
                return follow(host, itemLink(item));
            }
            return key !== 'Enter' && active instanceof HTMLAnchorElement && follow(host, active);
        }
        case 'preview_item': {
            const link = currentItem(doc)?.querySelector('a[data-peek]');
            if (!(link instanceof HTMLAnchorElement)) {
                return false;
            }
            host.preview(link);
            return true;
        }
        case 'next_paste':
            return follow(host, doc.querySelector('main a[data-next]'));
        case 'copy':
            return click(doc.querySelector('main .actions button[data-copy]:not([hidden]), main .actions button[data-e2e-copy]:not([hidden])'));
        case 'share':
            return click(doc.querySelector('main [data-share]'));
        case 'menu': {
            const menu = doc.querySelector('main .actions details.menu');
            if (!(menu instanceof HTMLDetailsElement)) {
                return false;
            }
            openMenu(menu);
            return true;
        }
        case 'raw':
            return follow(host, actionLink(doc, RAW_PATH));
        case 'edit':
            return follow(host, actionLink(doc, EDIT_PATH));
        case 'code_view':
            return follow(host, doc.querySelector('main .actions a[data-view-switch]') ?? actionLink(doc, VIEW_PATH));
        case 'react': {
            const picker = doc.querySelector('main [data-reactions][data-can="1"] details');
            if (!(picker instanceof HTMLDetailsElement)) {
                return false;
            }
            picker.open = true;
            const first = picker.querySelector('button[data-reaction]');
            if (first instanceof HTMLElement) {
                first.focus();
            }
            return true;
        }
        case 'submit':
            return submitFrom(target);
        default:
            return false;
    }
}

function keyName(event: KeyboardEvent): string | null {
    if (event.key === 'Enter' && (event.ctrlKey || event.metaKey) && !event.altKey && !event.shiftKey) {
        return event.ctrlKey ? 'Ctrl+Enter' : 'Meta+Enter';
    }
    if (event.ctrlKey || event.altKey || event.metaKey) {
        return null;
    }
    return KEY_NAME.test(event.key) ? event.key : null;
}

export function bindKeys(doc: Document, host: KeyHost, keymap: readonly Binding[] = KEYMAP): void {
    let pending: { readonly key: string; readonly at: number } | null = null;
    doc.addEventListener('keydown', (event) => {
        if (event.defaultPrevented || event.isComposing || event.repeat) {
            return;
        }
        const name = keyName(event);
        if (name === null) {
            pending = null;
            return;
        }
        const modified = name === 'Ctrl+Enter' || name === 'Meta+Enter';
        if (!modified && (name !== 'Escape' && (!host.shortcuts() || inField(event.target) || busy(doc)))) {
            pending = null;
            return;
        }
        const now = Date.now();
        const sequence = pending !== null && now - pending.at <= SEQUENCE_MS ? [pending.key, name] : [name];
        pending = null;
        const applicable = keymap.filter((binding) => scopeApplies(binding.scope, doc, host));
        const match = (keys: readonly string[]): Binding | undefined => applicable.find((binding) => binding.keys.some((alternative) => alternative.length === keys.length && alternative.every((key, i) => key === keys[i])));
        let found = match(sequence);
        if (found === undefined && sequence.length === 2) {
            found = match([name]);
        }
        if (found === undefined) {
            if (applicable.some((binding) => binding.keys.some((alternative) => alternative.length === 2 && alternative[0] === name))) {
                pending = { key: name, at: now };
            }
            return;
        }
        if (found.action === 'submit' && !modified) {
            return;
        }
        if (runAction(found.action, doc, host, event.target, name)) {
            event.preventDefault();
        }
    });
}
