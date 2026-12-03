import { flash } from '../motion/ink';
import { crossfadeRoot } from '../motion/theme';
import { queryAll } from './dom';
import { browserFetch, postForm, type Fetcher } from './http';
import { bracketed, t } from './i18n';
import { csrfToken, isTheme, readPrefs, type Prefs, type ThemeKey } from './islands';
import { toast } from './toast';

const HEX_COLOR = /^#[0-9a-fA-F]{6}$/;
const BRACKETS = /^\[\s*(.*?)\s*\]$/u;

interface LivePrefs {
    theme: ThemeKey;
    themes: readonly ThemeKey[];
    shortcuts: boolean;
}

const live: LivePrefs = { theme: 'classic', themes: ['classic', 'green'], shortcuts: true };
const boundForms = new WeakSet<HTMLFormElement>();
let fetcher: Fetcher = browserFetch;

export function loadPrefs(prefs: Prefs = readPrefs(), send: Fetcher = browserFetch): void {
    live.theme = prefs.theme;
    live.themes = prefs.themes;
    live.shortcuts = prefs.shortcuts;
    fetcher = send;
}

export function shortcutsOn(): boolean {
    return live.shortcuts;
}

export function currentTheme(): ThemeKey {
    return live.theme;
}

export function usableThemes(): readonly ThemeKey[] {
    return live.themes;
}

function label(button: Element | null, fallback: string): string {
    const text = button?.textContent.trim() ?? '';
    const inner = BRACKETS.exec(text)?.[1] ?? text;
    return inner === '' ? fallback : inner;
}

function themeButtons(doc: Document): HTMLButtonElement[] {
    return queryAll(doc, 'form[data-theme-form] button[name=theme]', HTMLButtonElement);
}

export function applyTheme(doc: Document, theme: ThemeKey): void {
    live.theme = theme;
    doc.documentElement.dataset['theme'] = theme;
    for (const button of themeButtons(doc)) {
        button.setAttribute('aria-pressed', button.value === theme ? 'true' : 'false');
    }
    const meta = doc.querySelector('meta[name="theme-color"]');
    const color = typeof getComputedStyle === 'function' ? getComputedStyle(doc.documentElement).getPropertyValue('--doxland-bg').trim() : '';
    if (meta instanceof HTMLMetaElement && HEX_COLOR.test(color)) {
        meta.content = color;
    }
    const manifest = doc.head.querySelector('link[rel="manifest"]');
    if (manifest instanceof HTMLLinkElement) {
        manifest.setAttribute('href', `/manifest/${theme}.webmanifest`);
    }
}

export function crossfadeTheme(doc: Document, theme: ThemeKey): Promise<void> {
    if (doc.documentElement.dataset['theme'] === theme) {
        applyTheme(doc, theme);
        return Promise.resolve();
    }
    return crossfadeRoot(doc, () => {
        applyTheme(doc, theme);
    });
}

export async function switchTheme(doc: Document, theme: ThemeKey, name: string = theme, pressed: HTMLElement | null = null): Promise<boolean> {
    if (!live.themes.includes(theme)) {
        return false;
    }
    const before = live.theme;
    void crossfadeTheme(doc, theme).then(() => {
        if (pressed !== null && pressed.isConnected) {
            flash(pressed);
        }
    });
    const outcome = await postForm(fetcher, '/prefs/theme', { theme, return_to: location.pathname }, csrfToken(), location.origin);
    if (outcome.kind === 'failed') {
        void crossfadeTheme(doc, before);
        toast(t('toastFailed'), 'error');
        return false;
    }
    toast(t('toastThemeChanged', { theme: name }), 'ok');
    return true;
}

export function applyShortcuts(doc: Document, on: boolean): void {
    live.shortcuts = on;
    for (const box of queryAll(doc, 'form[data-keys-form] input[type=checkbox][name=keys]', HTMLInputElement)) {
        box.checked = on;
    }
    for (const form of queryAll(doc, 'form[data-keys-form]', HTMLFormElement)) {
        const buttons = queryAll(form, 'button[name=keys]', HTMLButtonElement);
        const [toggle] = buttons;
        if (buttons.length === 1 && toggle !== undefined) {
            toggle.value = on ? '0' : '1';
            toggle.setAttribute('aria-pressed', on ? 'true' : 'false');
            toggle.textContent = bracketed(t(on ? 'keysStateOn' : 'keysStateOff'));
            continue;
        }
        for (const button of buttons) {
            button.setAttribute('aria-pressed', (button.value === '1') === on ? 'true' : 'false');
        }
    }
}

export async function switchShortcuts(doc: Document, on: boolean): Promise<boolean> {
    const before = live.shortcuts;
    applyShortcuts(doc, on);
    const outcome = await postForm(fetcher, '/prefs/keys', { keys: on ? '1' : '0', return_to: location.pathname }, csrfToken(), location.origin);
    if (outcome.kind === 'failed') {
        applyShortcuts(doc, before);
        toast(t('toastFailed'), 'error');
        return false;
    }
    toast(t(on ? 'toastKeysOn' : 'toastKeysOff'), 'ok');
    return true;
}

function bindThemeForm(doc: Document, form: HTMLFormElement): void {
    form.addEventListener('submit', (event) => {
        const submitter = event.submitter;
        const chosen = submitter instanceof HTMLButtonElement && submitter.name === 'theme' ? submitter.value : new FormData(form).get('theme');
        if (!isTheme(chosen) || !live.themes.includes(chosen)) {
            return;
        }
        event.preventDefault();
        if (chosen === live.theme) {
            return;
        }
        const button = submitter instanceof HTMLButtonElement ? submitter : null;
        void switchTheme(doc, chosen, label(button, chosen), button);
    });
}

function bindKeysForm(doc: Document, form: HTMLFormElement): void {
    const box = form.querySelector('input[type=checkbox][name=keys]');
    if (box instanceof HTMLInputElement) {
        box.addEventListener('change', () => {
            form.requestSubmit();
        });
    }
    form.addEventListener('submit', (event) => {
        const submitter = event.submitter;
        let on: boolean | null = null;
        if (submitter instanceof HTMLButtonElement && submitter.name === 'keys') {
            on = submitter.value === '1';
        } else if (box instanceof HTMLInputElement) {
            on = box.checked;
        }
        if (on === null) {
            return;
        }
        event.preventDefault();
        void switchShortcuts(doc, on);
    });
}

export function bindPrefForms(doc: Document): void {
    for (const form of queryAll(doc, 'form[data-theme-form]', HTMLFormElement)) {
        if (!boundForms.has(form)) {
            boundForms.add(form);
            bindThemeForm(doc, form);
        }
    }
    for (const form of queryAll(doc, 'form[data-keys-form]', HTMLFormElement)) {
        if (!boundForms.has(form)) {
            boundForms.add(form);
            bindKeysForm(doc, form);
        }
    }
}
