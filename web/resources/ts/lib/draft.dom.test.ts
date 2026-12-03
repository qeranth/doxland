import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { mount, need } from '../test/dom';
import { bindDraft, DRAFT_KEY, loadDraft, parseDraft } from './draft';

const FORM = `<form method="post" action="/new">
<input name="title" maxlength="120">
<textarea name="content"></textarea>
<select name="display"><option value="auto">auto</option><option value="text">text</option><option value="code">code</option></select>
<select name="syntax"><option value="text">plain text</option><option value="python">Python</option></select>
<select name="expiry"><option value="never">never</option><option value="1d">1 day</option></select>
<select name="visibility"><option value="public">public</option><option value="unlisted">unlisted</option></select>
<input type="number" name="max_views" value="">
<input type="checkbox" name="comments_enabled" value="1" checked>
<input type="checkbox" name="burn_after_read" value="1">
<input type="password" name="password">
</form>`;

function form(): { form: HTMLFormElement; content: HTMLTextAreaElement } {
    mount(FORM);
    return { form: need('form', HTMLFormElement), content: need('textarea', HTMLTextAreaElement) };
}

function type(node: HTMLInputElement | HTMLTextAreaElement, text: string): void {
    node.value = text;
    node.dispatchEvent(new Event('input', { bubbles: true }));
}

beforeEach(() => {
    sessionStorage.clear();
    vi.useFakeTimers();
});

afterEach(() => {
    vi.useRealTimers();
});

describe('drafts written only when the page is left', () => {
    it('never writes while typing, and writes on leave with everyone chosen, without the password', () => {
        const { form: f, content } = form();
        const draft = bindDraft(f, content, () => false, () => undefined);
        need('input[name=password]', HTMLInputElement).value = 'hunter2hunter2';
        need('select[name=syntax]', HTMLSelectElement).value = 'python';
        need('select[name=display]', HTMLSelectElement).value = 'code';
        type(need('input[name=title]', HTMLInputElement), 'notes');
        type(content, 'print(1)\n');
        vi.advanceTimersByTime(60_000);
        expect(sessionStorage.getItem(DRAFT_KEY)).toBeNull();
        draft.flush();
        const raw = sessionStorage.getItem(DRAFT_KEY) ?? '';
        expect(raw).not.toContain('hunter2');
        expect(loadDraft()).toEqual({ title: 'notes', content: 'print(1)\n', display: 'code', syntax: 'python', expiry: 'never', visibility: 'public', maxViews: '', comments: true, burn: false });
    });

    it('restores into an empty form and can be discarded', () => {
        sessionStorage.setItem(DRAFT_KEY, JSON.stringify({ title: 't', content: 'c', display: 'text', syntax: 'python', expiry: '1d', visibility: 'public', comments: false, burn: true }));
        const { form: f, content } = form();
        const changed = vi.fn();
        bindDraft(f, content, () => false, changed);
        expect(content.value).toBe('c');
        expect(need('select[name=display]', HTMLSelectElement).value).toBe('text');
        expect(need('select[name=expiry]', HTMLSelectElement).value).toBe('1d');
        expect(need('input[name=burn_after_read]', HTMLInputElement).checked).toBe(false);
        expect(changed).toHaveBeenCalledTimes(1);
        const banner = need('p.notice', HTMLParagraphElement);
        expect(banner.textContent).toContain('your unsent text was restored');
        need('p.notice button', HTMLButtonElement).click();
        expect(sessionStorage.getItem(DRAFT_KEY)).toBeNull();
        expect(content.value).toBe('');
        expect(document.querySelector('p.notice')).toBeNull();
    });

    it('never overwrites content the server rendered', () => {
        sessionStorage.setItem(DRAFT_KEY, JSON.stringify({ title: 't', content: 'old', syntax: 'text', expiry: 'never', visibility: 'public', comments: true, burn: false }));
        const { form: f, content } = form();
        content.value = 'cloned paste';
        bindDraft(f, content, () => false, () => undefined);
        expect(content.value).toBe('cloned paste');
    });

    it('ignores values that are not offered by the form', () => {
        sessionStorage.setItem(DRAFT_KEY, JSON.stringify({ title: 't', content: 'c', syntax: '<script>', expiry: 'forever', visibility: 'private', comments: true, burn: false }));
        const { form: f, content } = form();
        bindDraft(f, content, () => false, () => undefined);
        expect(need('select[name=syntax]', HTMLSelectElement).value).toBe('text');
        expect(need('select[name=visibility]', HTMLSelectElement).value).toBe('public');
    });

    it('keeps a canary typed before choosing a protected option out of every storage', () => {
        const { form: f, content } = form();
        let encrypting = false;
        const draft = bindDraft(f, content, () => encrypting, () => undefined);
        type(content, 'canary-7f3a');
        encrypting = true;
        need('select[name=visibility]', HTMLSelectElement).value = 'unlisted';
        f.dispatchEvent(new Event('change', { bubbles: true }));
        draft.flush();
        dispatchEvent(new Event('pagehide'));
        for (let index = 0; index < sessionStorage.length; index += 1) {
            expect(sessionStorage.getItem(sessionStorage.key(index) ?? '') ?? '').not.toContain('canary-7f3a');
        }
        for (let index = 0; index < localStorage.length; index += 1) {
            expect(localStorage.getItem(localStorage.key(index) ?? '') ?? '').not.toContain('canary-7f3a');
        }
    });

    it('writes on pagehide, deletes the draft at once when a protected option is chosen, and stops after a commit', () => {
        const controller = new AbortController();
        const { form: f, content } = form();
        let encrypting = false;
        const draft = bindDraft(f, content, () => encrypting, () => undefined, controller.signal);
        type(content, 'public words');
        dispatchEvent(new Event('pagehide'));
        expect(loadDraft()?.content).toBe('public words');
        encrypting = true;
        f.dispatchEvent(new Event('change', { bubbles: true }));
        expect(sessionStorage.getItem(DRAFT_KEY)).toBeNull();
        encrypting = false;
        draft.clear();
        draft.flush();
        expect(sessionStorage.getItem(DRAFT_KEY)).toBeNull();
        controller.abort();
        type(content, 'after leave');
        dispatchEvent(new Event('pagehide'));
        expect(sessionStorage.getItem(DRAFT_KEY)).toBeNull();
        expect(draft.unsaved()).toBe(false);
    });

    it('never restores a draft that is not public and still reads drafts stored before the view limit existed', () => {
        sessionStorage.setItem(DRAFT_KEY, JSON.stringify({ title: 't', content: 'c', syntax: 'python', expiry: '1d', visibility: 'unlisted', maxViews: '25', comments: false, burn: true }));
        const { form: f, content } = form();
        bindDraft(f, content, () => false, () => undefined);
        expect(content.value).toBe('');
        expect(sessionStorage.getItem(DRAFT_KEY)).toBeNull();
        expect(need('input[name=max_views]', HTMLInputElement).value).toBe('');
        expect(need('input[name=burn_after_read]', HTMLInputElement).checked).toBe(false);
        expect(parseDraft(JSON.stringify({ title: '', content: 'x', syntax: '', expiry: '', visibility: '', comments: true, burn: false }))?.maxViews).toBe('');
        expect(parseDraft(JSON.stringify({ title: '', content: 'x', syntax: '', expiry: '', visibility: '', comments: true, burn: false }))?.display).toBe('');
        expect(parseDraft(JSON.stringify({ title: '', content: 'x', display: 'raw', syntax: '', expiry: '', visibility: '', comments: true, burn: false }))).toBeNull();
        expect(parseDraft(JSON.stringify({ title: '', content: 'x', display: 7, syntax: '', expiry: '', visibility: '', comments: true, burn: false }))).toBeNull();
        expect(parseDraft(JSON.stringify({ title: '', content: 'x', syntax: '', expiry: '', visibility: '', maxViews: '0', comments: true, burn: false }))).toBeNull();
        expect(parseDraft(JSON.stringify({ title: '', content: 'x', syntax: '', expiry: '', visibility: '', maxViews: '10000', comments: true, burn: false }))).toBeNull();
    });

    it('reads and restores radio groups and finds the title without its name', () => {
        mount(
            '<form><input id="title" maxlength="120"><textarea name="content"></textarea>' +
                '<input type="radio" name="visibility" value="unlisted" checked><input type="radio" name="visibility" value="public">' +
                '<input type="radio" name="display" value="auto" checked><input type="radio" name="display" value="code">' +
                '<select name="syntax"><option value="auto">auto</option><option value="go">Go</option></select></form>',
        );
        const element = need('form', HTMLFormElement);
        const content = need('textarea', HTMLTextAreaElement);
        const changes: string[] = [];
        element.addEventListener('change', (event) => {
            changes.push((event.target as HTMLInputElement).name);
        });
        sessionStorage.setItem(DRAFT_KEY, JSON.stringify({ title: 'radio', content: 'r', display: 'code', syntax: 'go', expiry: '', visibility: 'public', comments: true, burn: false }));
        const draft = bindDraft(element, content, () => false, () => undefined);
        expect(need('#title', HTMLInputElement).value).toBe('radio');
        expect(need('input[name=visibility][value=public]', HTMLInputElement).checked).toBe(true);
        expect(need('input[name=display][value=code]', HTMLInputElement).checked).toBe(true);
        expect(need('select[name=syntax]', HTMLSelectElement).value).toBe('go');
        expect(changes).toEqual(['visibility', 'display', 'syntax']);
        type(content, 'later');
        vi.advanceTimersByTime(450);
        expect(loadDraft()?.content).toBe('r');
        draft.flush();
        expect(loadDraft()).toEqual({ title: 'radio', content: 'later', display: 'code', syntax: 'go', expiry: '', visibility: 'public', maxViews: '', comments: true, burn: false });
    });

    it('rejects malformed stored drafts', () => {
        expect(parseDraft('not json')).toBeNull();
        expect(parseDraft('null')).toBeNull();
        expect(parseDraft(JSON.stringify({ title: 1 }))).toBeNull();
        expect(parseDraft(JSON.stringify({ title: '', content: '', syntax: '', expiry: '', visibility: '', comments: 'yes', burn: false }))).toBeNull();
    });

    it('survives storage that throws', () => {
        const { form: f, content } = form();
        vi.spyOn(Storage.prototype, 'getItem').mockImplementation(() => {
            throw new DOMException('denied', 'SecurityError');
        });
        vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
            throw new DOMException('full', 'QuotaExceededError');
        });
        expect(() => bindDraft(f, content, () => false, () => undefined)).not.toThrow();
        type(content, 'x');
        expect(() => vi.advanceTimersByTime(1000)).not.toThrow();
    });
});
