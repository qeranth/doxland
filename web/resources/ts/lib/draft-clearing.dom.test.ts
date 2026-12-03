import { beforeEach, describe, expect, it } from 'vitest';

import { mount, need } from '../test/dom';
import { bindDraftClearing, DRAFT_KEY } from './draft';

const DRAFT = JSON.stringify({ title: 't', content: 'private text', syntax: 'text', expiry: 'never', visibility: 'private', comments: true, burn: false });

function submit(form: HTMLFormElement, prevent = false): void {
    const cancel = (event: Event): void => {
        event.preventDefault();
    };
    if (prevent) {
        document.addEventListener('submit', cancel, { capture: true });
    }
    form.dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }));
    document.removeEventListener('submit', cancel, { capture: true });
}

beforeEach(() => {
    sessionStorage.clear();
    sessionStorage.setItem(DRAFT_KEY, DRAFT);
});

describe('draft clearing on sign-out', () => {
    it('drops the unsent draft when a sign-out form is sent', () => {
        mount('<form method="post" action="/logout" data-clear-drafts><button type="submit">logout</button></form>');
        bindDraftClearing(document);
        submit(need('form', HTMLFormElement));
        expect(sessionStorage.getItem(DRAFT_KEY)).toBeNull();
    });

    it('keeps the draft when the sign-out was cancelled', () => {
        mount('<form method="post" action="/logout" data-clear-drafts><button type="submit">logout</button></form>');
        bindDraftClearing(document);
        submit(need('form', HTMLFormElement), true);
        expect(sessionStorage.getItem(DRAFT_KEY)).toBe(DRAFT);
    });

    it('leaves the draft alone for other forms', () => {
        mount('<form method="post" action="/language"><button type="submit">tr</button></form>');
        bindDraftClearing(document);
        submit(need('form', HTMLFormElement));
        expect(sessionStorage.getItem(DRAFT_KEY)).toBe(DRAFT);
    });
});
