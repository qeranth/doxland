import { FONTS_LOADED, renderBanner } from './banner-fonts';
import { t, type MessageKey } from './i18n';
import { toast } from './toast';

export const FONT_KEY = 'doxland:egg:font';
export const TAGLINE_KEY = 'doxland:egg:tagline';
const BANNER_WORD = 'DOXLAND';
const BUBBLE_WIDTH = 40;
const MAX_BUBBLE_LINES = 5;
const FORTUNES = 12;

export const MASCOT: readonly string[] = ['.--------.', '| o    o |', '|   ..   |', "|  '--'  |", "'--------'"];

const HIDDEN = ['sudo', 'fortune', 'say', 'xyzzy', 'rm'] as const;
export type HiddenCommand = (typeof HIDDEN)[number];

function session(): Storage | null {
    try {
        return typeof sessionStorage === 'object' ? sessionStorage : null;
    } catch {
        return null;
    }
}

function remember(key: string, value: string): void {
    try {
        session()?.setItem(key, value);
    } catch {
        return;
    }
}

function recall(key: string): string | null {
    try {
        return session()?.getItem(key) ?? null;
    } catch {
        return null;
    }
}

export function isHidden(command: string): command is HiddenCommand {
    return (HIDDEN as readonly string[]).includes(command);
}

export function wrapWords(words: string, width: number = BUBBLE_WIDTH, maxLines: number = MAX_BUBBLE_LINES): string[] {
    const lines: string[] = [];
    let line = '';
    for (const raw of words.split(/\s+/u)) {
        if (raw === '') {
            continue;
        }
        let word = raw;
        while ([...word].length > width) {
            const chars = [...word];
            if (line !== '') {
                lines.push(line);
                line = '';
            }
            lines.push(chars.slice(0, width).join(''));
            word = chars.slice(width).join('');
        }
        if (line === '') {
            line = word;
        } else if ([...line].length + 1 + [...word].length <= width) {
            line = `${line} ${word}`;
        } else {
            lines.push(line);
            line = word;
        }
    }
    if (line !== '') {
        lines.push(line);
    }
    return lines.slice(0, maxLines);
}

export function speech(words: string): string[] {
    const lines = wrapWords(words);
    if (lines.length === 0) {
        return [];
    }
    const width = Math.max(...lines.map((line) => [...line].length));
    const edge = '-'.repeat(width + 2);
    return [`.${edge}.`, ...lines.map((line) => `| ${line}${' '.repeat(width - [...line].length)} |`), `'${edge}'`, '   \\', '    \\', ...MASCOT.map((row) => `    ${row}`)];
}

export function fortune(random: () => number = Math.random): string {
    const index = 1 + Math.min(FORTUNES - 1, Math.floor(random() * FORTUNES));
    return t(`eggsFortune${String(index)}` as MessageKey);
}

export function runHidden(command: HiddenCommand, args: readonly string[], random: () => number = Math.random): string[] {
    switch (command) {
        case 'sudo':
            return [t('eggsSudo')];
        case 'fortune':
            return [fortune(random)];
        case 'say':
            return args.length === 0 ? speech(t('eggsXyzzy')) : speech(args.join(' '));
        case 'xyzzy':
            return [t('eggsXyzzy')];
        case 'rm':
            return [t('eggsRm')];
    }
}

function width(text: string): number {
    return Math.max(0, ...text.split('\n').map((line) => line.length));
}

export function applyBannerFont(doc: Document, key: string): boolean {
    let changed = false;
    for (const pre of doc.querySelectorAll('header pre.banner')) {
        if (!(pre instanceof HTMLElement)) {
            continue;
        }
        const rendered = renderBanner(BANNER_WORD, key);
        if (rendered.kind !== 'ok' || rendered.columns > Math.max(width(pre.dataset['eggOriginal'] ?? pre.textContent), 24)) {
            continue;
        }
        pre.dataset['eggOriginal'] ??= pre.textContent;
        pre.textContent = rendered.text;
        changed = true;
    }
    return changed;
}

export function konami(doc: Document, random: () => number = Math.random): void {
    const keys = FONTS_LOADED.map((font) => font.key).filter((key) => key !== recall(FONT_KEY));
    const key = keys[Math.min(keys.length - 1, Math.floor(random() * keys.length))];
    if (key !== undefined && applyBannerFont(doc, key)) {
        remember(FONT_KEY, key);
    }
    toast(t('eggsKonami'), 'ok');
}

export function tagline(doc: Document): void {
    const node = doc.querySelector('header .tagline');
    if (node instanceof HTMLElement) {
        node.textContent = t('eggsTagline');
        remember(TAGLINE_KEY, '1');
    }
}

export function restoreEggs(doc: Document): void {
    const font = recall(FONT_KEY);
    if (font !== null) {
        applyBannerFont(doc, font);
    }
    if (recall(TAGLINE_KEY) === '1') {
        tagline(doc);
    }
}
