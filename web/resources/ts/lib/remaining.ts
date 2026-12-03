import { el } from './dom';
import { tn } from './i18n';

export interface RemainingCounter {
    readonly output: HTMLElement;
    update(): void;
}

const counters = new WeakMap<HTMLTextAreaElement | HTMLInputElement, RemainingCounter>();
let sequence = 0;

export function remainingOf(value: string, max: number): number {
    return max - value.length;
}

function describedBy(control: HTMLElement, id: string): void {
    const tokens = (control.getAttribute('aria-describedby') ?? '').split(/\s+/).filter((token) => token !== '');
    if (!tokens.includes(id)) {
        tokens.push(id);
        control.setAttribute('aria-describedby', tokens.join(' '));
    }
}

function outputId(control: HTMLElement): string {
    const base = control.id !== '' && /^[A-Za-z][A-Za-z0-9_-]{0,63}$/.test(control.id) ? control.id : `field-${(sequence += 1).toString(36)}`;
    let id = `${base}-remaining`;
    while (document.getElementById(id) !== null) {
        id = `${base}-remaining-${(sequence += 1).toString(36)}`;
    }
    return id;
}

export function bindRemaining(control: HTMLTextAreaElement | HTMLInputElement): RemainingCounter | null {
    const existing = counters.get(control);
    if (existing !== undefined) {
        return existing;
    }
    const max = control.maxLength;
    if (!Number.isInteger(max) || max <= 0) {
        return null;
    }
    const output = el('small', { className: 'hint counter', attrs: { 'aria-live': 'polite', 'data-remaining-for': control.name } });
    output.id = outputId(control);
    control.after(output);
    describedBy(control, output.id);
    let last: number | null = null;
    const update = (): void => {
        const left = remainingOf(control.value, max);
        if (left === last) {
            return;
        }
        last = left;
        const over = left < 0;
        output.classList.toggle('over', over);
        output.hidden = !over && (max - left) * 5 < max * 4;
        output.textContent = over ? tn('remainingOver', -left) : tn('remaining', left);
    };
    control.addEventListener('input', update);
    control.form?.addEventListener('reset', () => {
        setTimeout(update, 0);
    });
    update();
    const counter: RemainingCounter = { output, update };
    counters.set(control, counter);
    return counter;
}

export function bindRemainingCounters(root: ParentNode, selector: string): RemainingCounter[] {
    const out: RemainingCounter[] = [];
    for (const node of root.querySelectorAll(selector)) {
        if (node instanceof HTMLTextAreaElement || node instanceof HTMLInputElement) {
            const counter = bindRemaining(node);
            if (counter !== null) {
                out.push(counter);
            }
        }
    }
    return out;
}
