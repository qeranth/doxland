import { queryAll } from './dom';
import type { WorkerFactory } from './e2e-client';
import { detectSyntax } from './intel-client';
import { displayOfHint, hintOf } from './intel-hint';
import { isLanguage } from './intel-model';

const DISPLAY = 'input[type=radio][name=display], input[type=radio][data-e2e-display], select[name=display], select[data-e2e-display]';
const SYNTAX = 'select[name=syntax], select[data-e2e-syntax]';

export interface Format {
    readonly display: string;
    readonly syntax: string;
}

function displayControls(root: ParentNode): (HTMLInputElement | HTMLSelectElement)[] {
    return [...queryAll(root, DISPLAY, HTMLInputElement), ...queryAll(root, DISPLAY, HTMLSelectElement)];
}

function syntaxControl(root: ParentNode): HTMLSelectElement | null {
    const node = root.querySelector(SYNTAX);
    return node instanceof HTMLSelectElement ? node : null;
}

export function formatControls(root: ParentNode): HTMLElement[] {
    const syntax = syntaxControl(root);
    return syntax === null ? displayControls(root) : [...displayControls(root), syntax];
}

export function readFormat(root: ParentNode): Format {
    const syntax = syntaxControl(root)?.value ?? 'auto';
    let display: string | null = null;
    for (const control of displayControls(root)) {
        if (control instanceof HTMLSelectElement) {
            display = control.value;
        } else if (control.checked) {
            display = control.value;
        }
    }
    return { display: display ?? (syntax !== 'text' && syntax !== 'auto' && isLanguage(syntax) ? 'code' : 'auto'), syntax };
}

function selectValue(select: HTMLSelectElement | null, value: string): boolean {
    if (select === null || ![...select.options].some((option) => option.value === value)) {
        return false;
    }
    select.value = value;
    return true;
}

export function writeFormat(root: ParentNode, hint: string): void {
    const { display, syntax } = displayOfHint(hint);
    for (const control of displayControls(root)) {
        if (control instanceof HTMLSelectElement) {
            selectValue(control, display);
        } else {
            control.checked = control.value === display;
        }
    }
    const select = syntaxControl(root);
    if (syntax === null || !selectValue(select, syntax)) {
        if (!selectValue(select, 'auto')) {
            selectValue(select, 'text');
        }
    }
}

export async function sealedHint(format: Format, intel: WorkerFactory | null, text: string, title: string): Promise<string | null> {
    const hint = hintOf(format.display, format.syntax);
    if (hint !== null) {
        return hint;
    }
    if (intel === null) {
        return 'text';
    }
    const detected = await detectSyntax(intel, text, title);
    return detected.kind === 'ok' ? detected.value.syntax : detected.kind === 'failed' ? 'text' : null;
}
