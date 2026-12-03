import { queryAll } from './dom';
import { t } from './i18n';

export type Visibility = 'public' | 'unlisted' | 'private' | 'crew';

export interface Choice {
    readonly visibility: Visibility;
    readonly burn: boolean;
    readonly views: boolean;
    readonly password: boolean;
}

export type WhoMode = 'any' | 'public' | 'protected';

export const NOTE_MS = 8000;

export function isVisibility(value: unknown): value is Visibility {
    return value === 'public' || value === 'unlisted' || value === 'private' || value === 'crew';
}

export function isProtected(choice: Choice): boolean {
    return choice.visibility !== 'public' || choice.burn || choice.views || choice.password;
}

export function commentsPossible(choice: Choice): boolean {
    return choice.visibility !== 'private' && !choice.burn && !choice.views;
}

export interface WhoParts {
    readonly fieldset: HTMLFieldSetElement;
    readonly radios: readonly HTMLInputElement[];
    readonly burn: HTMLInputElement | null;
    readonly views: HTMLInputElement | null;
    readonly viewsRow: HTMLElement | null;
    readonly maxViews: HTMLInputElement | null;
    readonly password: HTMLInputElement | null;
    readonly passwordRow: HTMLElement | null;
    readonly passwordInput: HTMLInputElement | null;
    readonly passwordRepeat: HTMLInputElement | null;
    readonly commentsRow: HTMLElement | null;
    readonly note: HTMLElement | null;
}

function one<T extends Element>(root: ParentNode, selector: string, kind: abstract new () => T): T | null {
    const node = root.querySelector(selector);
    return node instanceof kind ? node : null;
}

export function findWho(form: HTMLFormElement): WhoParts | null {
    const fieldset = one(form, 'fieldset[data-who]', HTMLFieldSetElement);
    if (fieldset === null) {
        return null;
    }
    const radios = queryAll(fieldset, 'input[type=radio][name=visibility]', HTMLInputElement).filter((radio) => isVisibility(radio.value));
    if (!radios.some((radio) => radio.value === 'public')) {
        return null;
    }
    const passwordInput = one(form, 'input[type=password][data-password]', HTMLInputElement);
    const passwordRepeat = one(form, 'input[type=password][data-password-repeat]', HTMLInputElement);
    return {
        fieldset,
        radios,
        burn: one(form, 'input[type=checkbox][name=burn_after_read][data-protect]', HTMLInputElement),
        views: one(form, 'input[type=checkbox][data-protect=views]', HTMLInputElement),
        viewsRow: one(form, '[data-views-row]', HTMLElement),
        maxViews: one(form, 'input[name=max_views]', HTMLInputElement),
        password: one(form, 'input[type=checkbox][data-protect=password]', HTMLInputElement),
        passwordRow: one(form, '[data-password-row]', HTMLElement),
        passwordInput: passwordInput !== null && passwordInput.name === '' ? passwordInput : null,
        passwordRepeat: passwordRepeat !== null && passwordRepeat.name === '' ? passwordRepeat : null,
        commentsRow: one(form, '[data-comments-row]', HTMLElement),
        note: one(form, '[data-who-note]', HTMLElement),
    };
}

export class WhoController {
    private noteTimer: ReturnType<typeof setTimeout> | null = null;
    private readonly listeners: ((choice: Choice) => void)[] = [];

    constructor(
        private readonly parts: WhoParts,
        private readonly canEncrypt: boolean,
        private readonly mode: WhoMode,
    ) {
        for (const radio of parts.radios) {
            radio.addEventListener('change', () => {
                if (radio.checked) {
                    this.visibilityChanged(radio.value);
                }
            });
        }
        for (const box of [parts.burn, parts.views, parts.password]) {
            box?.addEventListener('change', () => {
                if (box.checked) {
                    this.protectionTicked();
                }
                this.sync();
            });
        }
    }

    start(): void {
        const { radios, fieldset } = this.parts;
        for (const node of fieldset.querySelectorAll('[data-who-nojs]')) {
            node.remove();
        }
        const protectable = this.canEncrypt && this.mode !== 'public';
        for (const radio of radios) {
            radio.disabled = radio.value === 'public' ? this.mode === 'protected' : !protectable || radio.hasAttribute('data-who-guest') || (radio.value === 'crew' && radio.dataset['crewArmed'] !== '1');
        }
        if (!protectable) {
            this.select('public');
            if (!this.canEncrypt && this.mode !== 'public') {
                this.showNote(t('e2eUnavailable'));
            }
        } else if (this.mode === 'protected' && this.choice().visibility === 'public') {
            this.select('unlisted');
        }
        for (const box of [this.parts.burn, this.parts.views, this.parts.password]) {
            if (box !== null) {
                box.disabled = !protectable;
                if (box.disabled) {
                    box.checked = false;
                }
            }
        }
        this.sync();
    }

    onChange(listener: (choice: Choice) => void): void {
        this.listeners.push(listener);
    }

    choice(): Choice {
        const checked = this.parts.radios.find((radio) => radio.checked && !radio.disabled);
        const visibility = isVisibility(checked?.value) ? checked.value : 'public';
        return {
            visibility,
            burn: this.parts.burn?.checked === true,
            views: this.parts.views?.checked === true,
            password: this.parts.password?.checked === true,
        };
    }

    protected(): boolean {
        return isProtected(this.choice());
    }

    password(): { readonly value: string; readonly repeat: string | null } | null {
        if (this.parts.password?.checked !== true || this.parts.passwordInput === null) {
            return null;
        }
        return { value: this.parts.passwordInput.value, repeat: this.parts.passwordRepeat?.value ?? null };
    }

    focusPassword(repeat: boolean): void {
        (repeat ? this.parts.passwordRepeat : this.parts.passwordInput)?.focus();
    }

    clearPassword(): void {
        for (const input of [this.parts.passwordInput, this.parts.passwordRepeat]) {
            if (input !== null) {
                input.value = '';
            }
        }
    }

    private select(value: Visibility): void {
        for (const radio of this.parts.radios) {
            radio.checked = radio.value === value;
        }
    }

    private visibilityChanged(value: string): void {
        if (value === 'crew') {
            for (const box of [this.parts.burn, this.parts.views, this.parts.password]) {
                if (box !== null) {
                    box.checked = false;
                }
            }
            this.clearPassword();
        }
        if (value !== 'public') {
            this.showNote(null);
            this.sync();
            return;
        }
        const ticked = [this.parts.burn, this.parts.views, this.parts.password].filter((box) => box?.checked === true);
        for (const box of ticked) {
            if (box !== null) {
                box.checked = false;
            }
        }
        this.clearPassword();
        this.showNote(ticked.length > 0 ? t('newUnprotected') : null);
        this.sync();
    }

    private protectionTicked(): void {
        const visibility = this.choice().visibility;
        if (visibility === 'crew') {
            this.select('unlisted');
            return;
        }
        if (visibility !== 'public') {
            return;
        }
        this.select('unlisted');
        this.showNote(t('newProtectedNote'), true);
    }

    private showNote(text: string | null, announce = false): void {
        const note = this.parts.note;
        if (note === null) {
            return;
        }
        if (this.noteTimer !== null) {
            clearTimeout(this.noteTimer);
            this.noteTimer = null;
        }
        note.textContent = text ?? '';
        note.hidden = text === null;
        if (text !== null && announce) {
            note.setAttribute('role', 'status');
            this.noteTimer = setTimeout(() => {
                note.removeAttribute('role');
                this.noteTimer = null;
            }, NOTE_MS);
        }
    }

    private sync(): void {
        const choice = this.choice();
        const { viewsRow, maxViews, passwordRow, commentsRow } = this.parts;
        if (viewsRow !== null) {
            viewsRow.hidden = !choice.views;
        }
        if (maxViews !== null) {
            maxViews.disabled = !choice.views;
            if (choice.views && maxViews.value === '') {
                maxViews.value = '5';
            }
        }
        if (passwordRow !== null) {
            passwordRow.hidden = !choice.password;
        }
        if (!choice.password) {
            this.clearPassword();
        }
        if (commentsRow !== null) {
            commentsRow.hidden = !commentsPossible(choice);
            for (const input of queryAll(commentsRow, 'input', HTMLInputElement)) {
                input.disabled = commentsRow.hidden;
            }
        }
        for (const listener of this.listeners) {
            listener(choice);
        }
    }
}
