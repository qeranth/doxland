import enSource from '../../../lang/en/client.php?raw';
import trSource from '../../../lang/tr/client.php?raw';

import { ISLAND_ID } from '../lib/i18n';

const SOURCES = { en: enSource, tr: trSource } as const;
const CATEGORIES = { en: ['one', 'other'], tr: ['one', 'other'] } as const;
const ENTRY = /^\s*'([A-Za-z][A-Za-z0-9]*)' => (?:'((?:[^'\\]|\\.)*)'|"((?:[^"\\]|\\.)*)"),$/;

export type CatalogLocale = keyof typeof SOURCES;

export function messages(locale: CatalogLocale): Record<string, string | Record<string, string>> {
    const out: Record<string, string | Record<string, string>> = {};
    for (const line of SOURCES[locale].split('\n')) {
        const match = ENTRY.exec(line);
        if (match === null) {
            continue;
        }
        const [, key = '', single, double] = match;
        const text = (single ?? double ?? '').replace(/\\(['"\\])/g, '$1');
        if (!text.includes('|')) {
            out[key] = text;
            continue;
        }
        const forms = text.split('|');
        const mapped: Record<string, string> = {};
        CATEGORIES[locale].forEach((category, index) => {
            mapped[category] = (forms[index] ?? forms[forms.length - 1] ?? '').trim();
        });
        out[key] = mapped;
    }
    return out;
}

export function installCatalog(locale: CatalogLocale): void {
    document.getElementById(ISLAND_ID)?.remove();
    const island = document.createElement('script');
    island.type = 'application/json';
    island.id = ISLAND_ID;
    island.textContent = JSON.stringify({ locale, plurals: CATEGORIES[locale], messages: messages(locale) });
    document.head.append(island);
    document.documentElement.lang = locale;
}
