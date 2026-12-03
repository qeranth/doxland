import { el } from './dom';
import { bracketed, t, type MessageKey } from './i18n';
import type { Me } from './islands';
import { allowedFor, KEYMAP, type Action, type Binding } from './keys';
import { shortcutsOn, switchShortcuts } from './prefs';

const DIALOG_ID = 'keys-help';

export function actionKey(action: Action): MessageKey {
    const camel = action.replace(/_([a-z])/g, (_, char: string) => char.toUpperCase());
    return `keysAct${camel.charAt(0).toUpperCase()}${camel.slice(1)}` as MessageKey;
}

function keysCell(binding: Binding): HTMLTableCellElement {
    const cell = el('td', { className: 'keys-cell' });
    binding.keys.forEach((sequence, index) => {
        if (index > 0) {
            cell.append(` ${t('keysOr')} `);
        }
        sequence.forEach((key, position) => {
            if (position > 0) {
                cell.append(' ');
            }
            cell.append(el('kbd', { text: key, attrs: { dir: 'ltr' } }));
        });
    });
    return cell;
}

export function keysTable(me: Me | null, keymap: readonly Binding[] = KEYMAP): HTMLTableElement {
    const rows = keymap.filter((binding) => allowedFor(binding.scope, me));
    return el('table', { className: 'keys-table' }, [el('tbody', {}, rows.map((binding) => el('tr', {}, [keysCell(binding), el('td', { text: t(actionKey(binding.action)) })])))]);
}

function build(doc: Document, me: Me | null): HTMLDialogElement {
    const box = el('input', { attrs: { type: 'checkbox', id: 'keys-help-switch' } });
    box.checked = shortcutsOn();
    box.addEventListener('change', () => {
        void switchShortcuts(doc, box.checked).then((ok) => {
            if (!ok) {
                box.checked = shortcutsOn();
            }
        });
    });
    const close = el('button', { className: 'linkish', text: bracketed(t('termClose')), attrs: { type: 'button' } });
    const more = el('a', { text: bracketed(t('keysMore')) });
    more.href = '/keyboard';
    const dialog = el('dialog', { className: 'keys-help', attrs: { id: DIALOG_ID, 'aria-labelledby': 'keys-help-title' } }, [
        el('h2', { text: t('keysTitle'), attrs: { id: 'keys-help-title' } }),
        el('p', { className: 'keys-switch' }, [el('label', { attrs: { for: 'keys-help-switch' } }, [box, document.createTextNode(` ${t('keysSwitch')}`)])]),
        keysTable(me),
        el('p', {}, [more, document.createTextNode(' '), close]),
    ]);
    close.addEventListener('click', () => {
        dialog.close();
    });
    doc.body.append(dialog);
    return dialog;
}

export function openKeysHelp(doc: Document, me: Me | null): void {
    const found = doc.getElementById(DIALOG_ID);
    const dialog = found instanceof HTMLDialogElement ? found : build(doc, me);
    if (dialog.open) {
        return;
    }
    const opener = doc.activeElement;
    dialog.addEventListener(
        'close',
        () => {
            if (opener instanceof HTMLElement && opener.isConnected) {
                opener.focus();
            }
        },
        { once: true },
    );
    const box = dialog.querySelector('#keys-help-switch');
    if (box instanceof HTMLInputElement) {
        box.checked = shortcutsOn();
    }
    dialog.showModal();
}
