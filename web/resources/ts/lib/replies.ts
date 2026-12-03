import { closeDisclosure } from './disclose';
import { queryAll } from './dom';
import { USERNAME } from './islands';

const bound = new WeakSet<HTMLElement>();

function textareaOf(form: HTMLFormElement): HTMLTextAreaElement | null {
    const area = form.querySelector('textarea');
    return area instanceof HTMLTextAreaElement ? area : null;
}

export function prefill(area: HTMLTextAreaElement, name: string): void {
    if (!USERNAME.test(name) || area.value.trim() !== '') {
        return;
    }
    area.value = `@${name} `;
    area.setSelectionRange(area.value.length, area.value.length);
    area.dispatchEvent(new Event('input', { bubbles: true }));
}

function bindReply(doc: Document, details: HTMLDetailsElement): void {
    const form = details.querySelector('form[data-reply]');
    if (!(form instanceof HTMLFormElement)) {
        return;
    }
    const area = textareaOf(form);
    details.addEventListener('toggle', () => {
        if (!details.open) {
            return;
        }
        for (const other of queryAll(doc, 'details.reply[open]', HTMLDetailsElement)) {
            const otherForm = other.querySelector('form[data-reply]');
            const otherArea = otherForm instanceof HTMLFormElement ? textareaOf(otherForm) : null;
            if (other !== details && (otherArea === null || otherArea.value.trim() === '')) {
                void closeDisclosure(other);
            }
        }
        if (area !== null) {
            prefill(area, form.dataset['reply'] ?? '');
            area.focus();
        }
    });
    details.addEventListener('keydown', (event) => {
        if (event.key === 'Escape' && details.open && area !== null && area.value.trim() === '') {
            event.preventDefault();
            void closeDisclosure(details);
            details.querySelector('summary')?.focus();
        }
    });
}

export function bindReplies(doc: Document): void {
    for (const details of queryAll(doc, 'details.reply', HTMLDetailsElement)) {
        if (!bound.has(details)) {
            bound.add(details);
            bindReply(doc, details);
        }
    }
}
