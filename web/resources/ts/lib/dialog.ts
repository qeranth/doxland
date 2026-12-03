import { popIn, popOut } from '../motion/pop';
import { stopAll } from '../motion/run';
import { enter } from '../motion/stagger';
import { el } from './dom';
import { bracketed } from './i18n';

export function openDialog(dialog: HTMLDialogElement, origin: Element | null): Promise<void> {
    const pop = popIn(dialog, origin);
    const parts = Array.from(dialog.children).filter((child): child is HTMLElement => child instanceof HTMLElement && !child.hidden);
    enter(parts, { delay: 40 });
    return pop.finished.then(() => undefined);
}

export async function closeDialog(dialog: HTMLDialogElement): Promise<void> {
    await popOut(dialog).finished;
    dialog.close();
    stopAll(dialog);
}

export function confirmDialog(doc: Document, text: string, yes: string, no: string, origin: Element | null = null): Promise<boolean> {
    const restore = doc.activeElement instanceof HTMLElement ? doc.activeElement : null;
    const message = el('p', { text, attrs: { id: 'confirm-dialog-text' } });
    const stay = el('button', { className: 'btn primary', text: bracketed(no), attrs: { type: 'button' } });
    const leave = el('button', { className: 'linkish', text: bracketed(yes), attrs: { type: 'button' } });
    const dialog = el('dialog', { className: 'confirm-dialog', attrs: { 'aria-describedby': 'confirm-dialog-text', 'aria-modal': 'true' } }, [message, el('p', {}, [stay, doc.createTextNode(' '), leave])]);
    return new Promise((resolve) => {
        let answered = false;
        const answer = (value: boolean): void => {
            if (answered) {
                return;
            }
            answered = true;
            void closeDialog(dialog).then(() => {
                dialog.remove();
                restore?.focus({ preventScroll: true });
                resolve(value);
            });
        };
        stay.addEventListener('click', () => {
            answer(false);
        });
        leave.addEventListener('click', () => {
            answer(true);
        });
        dialog.addEventListener('cancel', (event) => {
            event.preventDefault();
            answer(false);
        });
        doc.body.append(dialog);
        dialog.showModal();
        stay.focus();
        void openDialog(dialog, origin);
    });
}
