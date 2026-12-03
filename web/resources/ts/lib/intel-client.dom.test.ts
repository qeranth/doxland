import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { scriptedWorkers as fake } from '../test/intel-fake';
import { mixed } from '../test/intel-docs';
import { terminateAll, type WorkerFactory } from './e2e-client';
import { analyzeDocument, detectSyntax, INTEL_TIMEOUT_MS } from './intel-client';
import { LIMITS } from './intel-model';
import { parseIntelRequest, readIntelReply } from './intel-protocol';

const DOCUMENT = JSON.stringify(mixed());
const INPUT = { text: 'the importer', title: 'notes.txt', syntax: '', view: 'auto' } as const;

afterEach(() => {
    vi.useRealTimers();
});

describe('intel worker protocol', () => {
    it('accepts only exact, bounded requests', () => {
        expect(parseIntelRequest({ type: 'analyze', text: 'x', title: '', syntax: 'python', view: 'code', highlight: true })).toEqual({ type: 'analyze', text: 'x', title: '', syntax: 'python', view: 'code', highlight: true });
        expect(parseIntelRequest({ type: 'detect', text: 'x', title: 't' })).toEqual({ type: 'detect', text: 'x', title: 't' });
        for (const request of [
            null,
            'analyze',
            { type: 'analyze', text: 'x', title: '', syntax: '', view: 'auto' },
            { type: 'analyze', text: 'x', title: '', syntax: '', view: 'auto', highlight: 1 },
            { type: 'analyze', text: 'x', title: '', syntax: 'cobol', view: 'auto', highlight: true },
            { type: 'analyze', text: 'x', title: '', syntax: '', view: 'raw', highlight: true },
            { type: 'analyze', text: 'x'.repeat(LIMITS.contentChars + 1), title: '', syntax: '', view: 'auto', highlight: true },
            { type: 'analyze', text: 'x', title: 'x'.repeat(LIMITS.titleChars + 1), syntax: '', view: 'auto', highlight: true },
            { type: 'analyze', text: 'x', title: '', syntax: '', view: 'auto', highlight: true, extra: 1 },
            { type: 'detect', text: 'x' },
            { type: 'detect', text: 1, title: '' },
            { type: 'seal', text: 'x', title: '' },
        ]) {
            expect(parseIntelRequest(request)).toBeNull();
        }
    });

    it('reads only well-formed replies', () => {
        expect(readIntelReply({ type: 'document', json: '{}' })).toEqual({ type: 'document', json: '{}' });
        expect(readIntelReply({ type: 'detection', syntax: 'go', confidence: 90, source: 'structure' })).toEqual({ type: 'detection', syntax: 'go', confidence: 90, source: 'structure' });
        expect(readIntelReply({ type: 'failed', code: 'engine' })).toEqual({ type: 'failed', code: 'engine' });
        for (const reply of [
            null,
            { type: 'document', json: 1 },
            { type: 'document', json: ' '.repeat(LIMITS.documentJson + 1) },
            { type: 'document', json: '{}', extra: true },
            { type: 'detection', syntax: 'go', confidence: 90 },
            { type: 'detection', syntax: 'go', confidence: 90, source: 'guess' },
            { type: 'failed', code: 'boom' },
            { type: 'progress' },
        ]) {
            expect(readIntelReply(reply)).toBeNull();
        }
    });
});

describe('intel tasks', () => {
    beforeEach(() => {
        terminateAll();
    });

    it('returns the validated document from one worker and terminates it', async () => {
        const workers = fake([() => ({ type: 'document', json: DOCUMENT })]);
        const outcome = await analyzeDocument(workers.factory, INPUT);
        expect(outcome.kind).toBe('ok');
        expect(workers.requests).toEqual([{ type: 'analyze', ...INPUT, highlight: true }]);
        expect(workers.terminated()).toBe(1);
    });

    it('retries once without highlighting when the first attempt fails, then gives up', async () => {
        const retried = fake([() => ({ type: 'failed', code: 'engine' }), () => ({ type: 'document', json: DOCUMENT })]);
        expect((await analyzeDocument(retried.factory, INPUT)).kind).toBe('ok');
        expect(retried.requests.map((request) => Reflect.get(request as object, 'highlight'))).toEqual([true, false]);
        const broken = fake([() => ({ type: 'document', json: '{"v":2}' }), () => ({ type: 'document', json: 'not json' })]);
        expect((await analyzeDocument(broken.factory, INPUT)).kind).toBe('failed');
        expect(broken.requests).toHaveLength(2);
        const wrongView = fake([() => ({ type: 'document', json: DOCUMENT }), () => ({ type: 'document', json: DOCUMENT })]);
        expect((await analyzeDocument(wrongView.factory, { ...INPUT, view: 'text' })).kind).toBe('failed');
        const garbage = fake([() => ({ type: 'detection', syntax: 'go', confidence: 1, source: 'model' }), () => 'garbage']);
        expect((await analyzeDocument(garbage.factory, INPUT)).kind).toBe('failed');
    });

    it('terminates a worker that takes longer than the budget and retries once', async () => {
        vi.useFakeTimers();
        const slow = fake([null, null]);
        const pending = analyzeDocument(slow.factory, INPUT);
        await vi.advanceTimersByTimeAsync(INTEL_TIMEOUT_MS + 1);
        expect(slow.requests).toHaveLength(2);
        expect(slow.terminated()).toBe(1);
        await vi.advanceTimersByTimeAsync(INTEL_TIMEOUT_MS + 1);
        expect((await pending).kind).toBe('failed');
        expect(slow.terminated()).toBe(2);
    });

    it('reports a page-wide cancel without retrying', async () => {
        const stuck = fake([null, null]);
        const pending = analyzeDocument(stuck.factory, INPUT);
        await Promise.resolve();
        await Promise.resolve();
        terminateAll();
        expect((await pending).kind).toBe('cancelled');
        expect(stuck.requests.length).toBeLessThanOrEqual(1);
    });

    it('never starts a worker for input past the bounds', async () => {
        const unused = fake([]);
        expect((await analyzeDocument(unused.factory, { ...INPUT, text: 'x'.repeat(LIMITS.contentChars + 1) })).kind).toBe('failed');
        expect((await detectSyntax(unused.factory, 'x', 'x'.repeat(LIMITS.titleChars + 1))).kind).toBe('failed');
        expect(unused.requests).toEqual([]);
    });

    it('detects a syntax and refuses a reply outside the closed list', async () => {
        const good = fake([() => ({ type: 'detection', syntax: 'rust', confidence: 88, source: 'model' })]);
        expect(await detectSyntax(good.factory, 'fn main() {}', '')).toEqual({ kind: 'ok', value: { syntax: 'rust', confidence: 88, source: 'model' } });
        expect(good.requests).toEqual([{ type: 'detect', text: 'fn main() {}', title: '' }]);
        const bad = fake([() => ({ type: 'detection', syntax: 'klingon', confidence: 88, source: 'model' })]);
        expect((await detectSyntax(bad.factory, 'x', '')).kind).toBe('failed');
        const unavailable: WorkerFactory = () => Promise.reject(new Error('no worker'));
        expect((await detectSyntax(unavailable, 'x', '')).kind).toBe('failed');
    });
});
