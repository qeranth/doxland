export type Rank = 'user' | 'rich' | 'elite';
export type ThemeKey = 'classic' | 'green' | 'amber' | 'ice' | 'white';

export interface Me {
    readonly username: string;
    readonly rank: Rank | null;
    readonly joined: Date | null;
    readonly staff: boolean;
}

export interface Prefs {
    readonly theme: ThemeKey;
    readonly themes: readonly ThemeKey[];
    readonly shortcuts: boolean;
}

export const THEMES: readonly ThemeKey[] = ['classic', 'green', 'amber', 'ice', 'white'];
export const FREE_THEMES: readonly ThemeKey[] = ['classic', 'green'];
export const USERNAME = /^[A-Za-z0-9_]{3,24}$/;

const MAX_ISLAND_CHARS = 65_536;
const JOINED = /^[0-9]{4}-[0-9]{2}-[0-9]{2}(?:T[0-9]{2}:[0-9]{2}(?::[0-9]{2}(?:\.[0-9]{1,6})?)?(?:Z|[+-][0-9]{2}:[0-9]{2}))?$/;
const CSRF = /^[A-Za-z0-9+/=_-]{16,256}$/;
const DEFAULT_PREFS: Prefs = { theme: 'classic', themes: FREE_THEMES, shortcuts: true };

export function readIsland(id: string, max = MAX_ISLAND_CHARS): unknown {
    const node = document.getElementById(id);
    if (!(node instanceof HTMLScriptElement) || node.type !== 'application/json') {
        return undefined;
    }
    const text = node.textContent;
    if (text.length > max) {
        return undefined;
    }
    try {
        return JSON.parse(text);
    } catch {
        return undefined;
    }
}

export function islandText(id: string, max: number): string | null {
    const value = readIsland(id, max + 2);
    return typeof value === 'string' && value.length > 0 && value.length <= max ? value : null;
}

function fields(value: unknown): Readonly<Record<string, unknown>> | null {
    return typeof value === 'object' && value !== null && !Array.isArray(value) ? (value as Readonly<Record<string, unknown>>) : null;
}

export function isTheme(value: unknown): value is ThemeKey {
    return typeof value === 'string' && (THEMES as readonly string[]).includes(value);
}

function isRank(value: unknown): value is Rank {
    return value === 'user' || value === 'rich' || value === 'elite';
}

function joinedDate(value: unknown): Date | null {
    if (typeof value !== 'string' || !JOINED.test(value)) {
        return null;
    }
    const date = new Date(value.length === 10 ? `${value}T00:00:00Z` : value);
    return Number.isNaN(date.getTime()) ? null : date;
}

export function parseMe(value: unknown): Me | null {
    const data = fields(value);
    if (data === null) {
        return null;
    }
    const username = data['username'];
    const rank = data['rank'] ?? null;
    if (typeof username !== 'string' || !USERNAME.test(username) || (rank !== null && !isRank(rank))) {
        return null;
    }
    return { username, rank, joined: joinedDate(data['joined']), staff: data['staff'] === true };
}

export function parsePrefs(value: unknown): Prefs {
    const data = fields(value);
    if (data === null) {
        return DEFAULT_PREFS;
    }
    const listed = Array.isArray(data['themes']) ? data['themes'].filter(isTheme) : [];
    const themes = THEMES.filter((theme) => FREE_THEMES.includes(theme) || listed.includes(theme));
    const theme = isTheme(data['theme']) && themes.includes(data['theme']) ? data['theme'] : 'classic';
    return { theme, themes, shortcuts: data['shortcuts'] !== false };
}

export function readMe(): Me | null {
    return parseMe(readIsland('doxland-me'));
}

export function readPrefs(): Prefs {
    return parsePrefs(readIsland('doxland-prefs'));
}

export function csrfToken(): string | null {
    const meta = document.querySelector('meta[name="csrf-token"]');
    const value = meta instanceof HTMLMetaElement ? meta.content : '';
    return CSRF.test(value) ? value : null;
}
