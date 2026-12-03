export interface LineRange {
    readonly start: number;
    readonly end: number;
}

export interface Fragment {
    readonly secret: readonly string[];
    readonly lines: LineRange | null;
    readonly hide: boolean;
}

const SECRET_ITEM = /^(?:(?:k|k2|h2)=[A-Za-z0-9_-]{43}|p2=[A-Za-z0-9_-]{22})$/;
const LINES_PATTERN = /^L([1-9][0-9]{0,6})(?:-L([1-9][0-9]{0,6}))?$/;
const HIDE_ITEM = 'hide';
export const MAX_FRAGMENT_CHARS = 8192;
const MAX_PARTS = 16;
const EMPTY: Fragment = { secret: [], lines: null, hide: false };

let remembered: string | null = null;

function rawOf(hash: string): string {
    return hash.startsWith('#') ? hash.slice(1) : hash;
}

export function parseFragment(hash: string): Fragment {
    const raw = rawOf(hash);
    if (raw.length > MAX_FRAGMENT_CHARS) {
        return EMPTY;
    }
    const secret: string[] = [];
    let lines: LineRange | null = null;
    let hide = false;
    for (const part of raw.split('&', MAX_PARTS)) {
        if (SECRET_ITEM.test(part)) {
            secret.push(part);
            continue;
        }
        if (part === HIDE_ITEM) {
            hide = true;
            continue;
        }
        const match = LINES_PATTERN.exec(part);
        if (match !== null && lines === null) {
            const start = Number(match[1]);
            const end = match[2] === undefined ? start : Number(match[2]);
            lines = start <= end ? { start, end } : { start: end, end: start };
        }
    }
    return { secret, lines, hide };
}

export function formatFragment(fragment: Fragment): string {
    const parts = [...fragment.secret];
    if (fragment.lines !== null) {
        const { start, end } = fragment.lines;
        parts.push(start === end ? `L${start}` : `L${start}-L${end}`);
    }
    if (fragment.hide) {
        parts.push(HIDE_ITEM);
    }
    return parts.length === 0 ? '' : `#${parts.join('&')}`;
}

export function secretItem(fragment: Fragment): string | null {
    return fragment.secret.find((item) => !item.startsWith('h2=')) ?? null;
}

export function rememberLink(hash: string): void {
    const raw = rawOf(hash);
    if (raw.length <= MAX_FRAGMENT_CHARS && parseFragment(raw).secret.length > 0) {
        remembered = raw;
    }
}

export function forgetLink(): void {
    remembered = null;
}

export function linkFragment(): string {
    return remembered ?? rawOf(location.hash);
}

export function keyInAddressBar(): boolean {
    return parseFragment(location.hash).secret.length > 0;
}

export function currentFragment(keyOnly = false): string {
    const secret = parseFragment(linkFragment()).secret;
    return formatFragment({ secret, lines: keyOnly ? null : parseFragment(location.hash).lines, hide: false });
}
