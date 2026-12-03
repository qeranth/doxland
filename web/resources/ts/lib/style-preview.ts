import { queryAll } from './dom';

export const RICH_COLOURS = ['ember', 'amber', 'mint', 'sky', 'iris', 'rose'] as const;
export const ELITE_COLOURS = ['lemon', 'lime', 'cobalt', 'orchid', 'sand', 'frost'] as const;
export const TWO_TONES = ['dawn', 'lagoon', 'nebula', 'aurora'] as const;
export const EFFECTS = ['none', 'glow', 'shimmer', 'sparkle', 'glitch'] as const;
const RICH_EFFECTS: readonly string[] = ['none', 'glow'];
const USERNAME = /^[a-z0-9_]{3,24}$/;
const STYLE_CLASS = /^nm-(?:col|c-[a-z]+|g-[a-z]+|fx-[a-z]+|r-[a-z]+|still)$/;

export type Rank = 'rich' | 'elite';

export interface StyleChoice {
    readonly colour: string | null;
    readonly effect: string;
}

export function coloursFor(rank: Rank): readonly string[] {
    return rank === 'rich' ? RICH_COLOURS : [...RICH_COLOURS, ...ELITE_COLOURS, ...TWO_TONES];
}

export function effectsFor(rank: Rank): readonly string[] {
    return rank === 'rich' ? RICH_EFFECTS : EFFECTS;
}

export function styleClasses(rank: Rank, choice: StyleChoice): string[] | null {
    const colourOk = choice.colour === null || coloursFor(rank).includes(choice.colour);
    if (!colourOk || !effectsFor(rank).includes(choice.effect)) {
        return null;
    }
    const classes: string[] = [];
    if (choice.colour !== null) {
        classes.push('nm-col', (TWO_TONES as readonly string[]).includes(choice.colour) ? `nm-g-${choice.colour}` : `nm-c-${choice.colour}`);
    } else if (choice.effect !== 'none') {
        classes.push(`nm-r-${rank}`);
    }
    if (choice.effect !== 'none') {
        classes.push(`nm-fx-${choice.effect}`);
    }
    return classes;
}

function rankOf(wrap: Element): Rank | null {
    const badge = wrap.querySelector('.rank');
    if (badge === null) {
        return null;
    }
    if (badge.classList.contains('rank-elite')) {
        return 'elite';
    }
    return badge.classList.contains('rank-rich') ? 'rich' : null;
}

function selected(select: HTMLSelectElement | null, fallback: string): string {
    if (select === null) {
        return fallback;
    }
    const value = select.value;
    return [...select.options].some((option) => option.value === value) ? value : fallback;
}

export function applyPreview(name: HTMLElement, rank: Rank, choice: StyleChoice): boolean {
    const classes = styleClasses(rank, choice);
    if (classes === null) {
        return false;
    }
    for (const value of [...name.classList]) {
        if (STYLE_CLASS.test(value)) {
            name.classList.remove(value);
        }
    }
    name.classList.add(...classes);
    const username = name.textContent.trim();
    if (choice.effect === 'glitch' && USERNAME.test(username)) {
        name.dataset['n'] = username;
    } else {
        delete name.dataset['n'];
    }
    return true;
}

export function bindStylePreview(root: ParentNode): void {
    const colour = root.querySelector('select[data-style-preview="colour"]');
    const effect = root.querySelector('select[data-style-preview="effect"]');
    const target = root.querySelector('[data-style-target]');
    if (!(target instanceof HTMLElement) || (!(colour instanceof HTMLSelectElement) && !(effect instanceof HTMLSelectElement))) {
        return;
    }
    const name = target.matches('.nm') ? target : target.querySelector('.nm');
    const wrap = target.closest('.nm-wrap') ?? target;
    const rank = rankOf(wrap);
    if (!(name instanceof HTMLElement) || rank === null || name.classList.contains('nm-staff')) {
        return;
    }
    const update = (): void => {
        const colourValue = selected(colour instanceof HTMLSelectElement ? colour : null, 'default');
        applyPreview(name, rank, { colour: colourValue === 'default' || colourValue === '' ? null : colourValue, effect: selected(effect instanceof HTMLSelectElement ? effect : null, 'none') });
    };
    for (const select of queryAll(root, 'select[data-style-preview]', HTMLSelectElement)) {
        select.addEventListener('change', update);
    }
}
