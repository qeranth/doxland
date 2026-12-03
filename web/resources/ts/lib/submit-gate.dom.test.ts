import { describe, expect, it } from 'vitest';

import { flush, mount, need } from '../test/dom';
import { gateFor, type Preparer } from './submit-gate';

interface Sink {
    readonly submitters: (string | null)[];
}

function setup(): { form: HTMLFormElement; button: HTMLButtonElement; sink: Sink } {
    mount('<form method="post" action="/new"><input name="title"><button id="go" type="submit" name="op" value="create">[ create ]</button></form>');
    const form = need('form', HTMLFormElement);
    const button = need('#go', HTMLButtonElement);
    return { form, button, sink: { submitters: [] } };
}

function attachSink(form: HTMLFormElement, sink: Sink): void {
    form.addEventListener('submit', (event) => {
        if (!event.defaultPrevented) {
            const submitter = event.submitter;
            sink.submitters.push(submitter instanceof HTMLButtonElement ? submitter.id : null);
        }
        event.preventDefault();
    });
}

class Controlled implements Preparer {
    readonly calls: string[] = [];
    isReady = false;
    result = true;
    allowApply = true;
    private release: ((value: boolean) => void) | null = null;

    constructor(readonly order: number) {}

    ready(): boolean {
        return this.isReady;
    }

    prepare(): Promise<boolean> {
        this.calls.push('prepare');
        return new Promise((resolve) => {
            this.release = resolve;
        });
    }

    finish(): void {
        this.isReady = true;
        this.release?.(this.result);
    }

    apply(): boolean {
        this.calls.push('apply');
        return this.allowApply;
    }

    reset(): void {
        this.calls.push('reset');
    }
}

describe('submit gate', () => {
    it('passes straight through when every preparer is ready', () => {
        const { form, button, sink } = setup();
        const gate = gateFor(form);
        const preparer = new Controlled(0);
        preparer.isReady = true;
        gate.addPreparer(preparer);
        attachSink(form, sink);
        form.requestSubmit(button);
        expect(sink.submitters).toEqual(['go']);
        expect(preparer.calls).toEqual(['apply']);
    });

    it('holds the submit until preparation finishes, then submits once with the same button', async () => {
        const { form, button, sink } = setup();
        const gate = gateFor(form);
        const preparer = new Controlled(0);
        gate.addPreparer(preparer);
        const commits: number[] = [];
        gate.onCommit(() => commits.push(1));
        attachSink(form, sink);
        form.requestSubmit(button);
        form.requestSubmit(button);
        expect(sink.submitters).toEqual([]);
        expect(gate.busy()).toBe(true);
        preparer.finish();
        await flush();
        expect(sink.submitters).toEqual(['go']);
        expect(preparer.calls).toEqual(['prepare', 'apply']);
        expect(commits).toEqual([1]);
        form.requestSubmit(button);
        expect(sink.submitters).toEqual(['go']);
    });

    it('resubmits from a later task even when preparation settles within the submit event', async () => {
        const { form, button, sink } = setup();
        const gate = gateFor(form);
        const calls: string[] = [];
        gate.addPreparer({
            order: 0,
            ready: () => false,
            prepare: () => {
                calls.push('prepare');
                return Promise.resolve(true);
            },
            apply: () => {
                calls.push('apply');
                return true;
            },
            reset: () => undefined,
        });
        attachSink(form, sink);
        form.requestSubmit(button);
        for (let i = 0; i < 20; i += 1) {
            await Promise.resolve();
        }
        expect(sink.submitters).toEqual([]);
        expect(gate.busy()).toBe(true);
        form.requestSubmit(button);
        await flush();
        expect(sink.submitters).toEqual(['go']);
        expect(calls).toEqual(['prepare', 'apply']);
        expect(gate.busy()).toBe(false);
    });

    it('runs preparers in order and stops when one refuses', async () => {
        const { form, button, sink } = setup();
        const gate = gateFor(form);
        const late = new Controlled(10);
        const early = new Controlled(0);
        gate.addPreparer(late);
        gate.addPreparer(early);
        attachSink(form, sink);
        form.requestSubmit(button);
        expect(early.calls).toEqual(['prepare']);
        expect(late.calls).toEqual([]);
        early.result = false;
        early.finish();
        await flush();
        expect(late.calls).toEqual([]);
        expect(sink.submitters).toEqual([]);
    });

    it('cancels the submission when apply refuses', () => {
        const { form, button, sink } = setup();
        const gate = gateFor(form);
        const preparer = new Controlled(0);
        preparer.isReady = true;
        preparer.allowApply = false;
        gate.addPreparer(preparer);
        attachSink(form, sink);
        form.requestSubmit(button);
        expect(sink.submitters).toEqual([]);
    });

    it('resets preparers when the page comes back from the back-forward cache', () => {
        const { form } = setup();
        const gate = gateFor(form);
        const preparer = new Controlled(0);
        gate.addPreparer(preparer);
        const restored = new Event('pageshow');
        Object.defineProperty(restored, 'persisted', { value: true });
        window.dispatchEvent(restored);
        expect(preparer.calls).toContain('reset');
    });

    it('returns the same gate for a form', () => {
        const { form } = setup();
        expect(gateFor(form)).toBe(gateFor(form));
    });
});
