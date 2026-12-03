import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import qrVectors from '../../../../docs/vectors/qr.json';
import { mount, need, setHash } from '../test/dom';
import { inProcessWorkers, until, type InProcessWorkers } from '../test/e2e-worker';
import { loadVectors } from '../test/vectors';
import { parseDiff } from './diff-model';
import { pairs, renderDiff } from './diff';
import { terminateAll, type WorkerFactory, type WorkerLike } from './e2e-client';
import { bindEncryptedDiff, diffPath, readDiffReply } from './e2e-diff';
import { bindReviewAttachment } from './e2e-report';
import { bindModeratorReview } from './e2e-review';
import { forgetLink } from './fragment';
import { encodeQr, qrAscii, qrUnicode } from './qr';
import { bindQrClient, shareUrl } from './qr-share';
import { gateFor } from './submit-gate';

const { main } = loadVectors();

function vector(name: string): (typeof main.pastes)[number] {
    const found = main.pastes.find((item) => item.name === name);
    if (found === undefined) {
        throw new Error(name);
    }
    return found;
}

function island(id: string, value: unknown): string {
    return `<script type="application/json" id="${id}">${JSON.stringify(value)}</script>`;
}

const SAMPLE_DIFF = {
    from: 2,
    to: 3,
    mode: 'lines',
    identical: false,
    stats: { added: 2, removed: 1, unchanged: 45 },
    hunks: [
        {
            old_start: 10,
            old_count: 4,
            new_start: 10,
            new_count: 5,
            lines: [
                ['eq', 10, 10, [['t', 'server {']], false],
                ['del', 11, null, [['t', '    listen '], ['d', '8080'], ['t', ';']], false],
                ['ins', null, 11, [['t', '    listen '], ['a', '127.0.0.1:8080'], ['t', ';‮']], false],
                ['ins', null, 12, [['a', '    server_name example;']], true],
                ['eq', 12, 13, [['t', '}']], false],
            ],
        },
    ],
    truncated: false,
};

let workers: InProcessWorkers;
let fetchSpy: ReturnType<typeof vi.fn>;

beforeEach(() => {
    workers = inProcessWorkers();
    fetchSpy = vi.fn(() => Promise.reject(new Error('no network')));
    vi.stubGlobal('fetch', fetchSpy);
    vi.stubGlobal('Worker', class {});
    vi.stubGlobal('isSecureContext', true);
    forgetLink();
});

afterEach(() => {
    terminateAll();
});

describe('report key attachment', () => {
    const FORM = (extra: string): string =>
        `<form method="post" action="/p/Ab3dE5gH9jK1/report" class="form" data-keep-fragment>${extra}<input type="hidden" name="review_token" value="" data-e2e-review-token><fieldset class="e2e-attach" data-e2e-attach hidden><input type="checkbox" data-e2e-attach-toggle><p class="hint" data-e2e-attach-status></p></fieldset><button type="submit">[ report ]</button></form>`;

    it('builds exactly the vector review token after the passphrase and attaches it only on request', async () => {
        const review = main.reviews.find((item) => item.comment === undefined);
        const item = vector(review?.paste ?? '');
        mount(FORM('') + island('doxland-e2e-envelope', item.armored));
        history.replaceState(null, '', `/p/Ab3dE5gH9jK1/report#${item.fragment}`);
        const attachment = bindReviewAttachment(document, workers.factory);
        expect(attachment).not.toBeNull();
        expect(need('[data-e2e-attach]', HTMLElement).hidden).toBe(false);
        expect(workers.requests).toEqual([]);
        expect(attachment?.ready()).toBe(true);
        const toggle = need('input[data-e2e-attach-toggle]', HTMLInputElement);
        toggle.click();
        await until(() => document.querySelector('#e2e-attach-pass') !== null);
        const input = need('#e2e-attach-pass', HTMLInputElement);
        input.value = item.passphrase ?? '';
        input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter' }));
        expect(input.value).toBe('');
        await until(() => need('input[name=review_token]', HTMLInputElement).value !== '');
        expect(need('input[name=review_token]', HTMLInputElement).value).toBe(review?.token);
        expect(need('[data-e2e-attach-status]', HTMLElement).textContent).toContain('exactly this version');
        toggle.click();
        expect(need('input[name=review_token]', HTMLInputElement).value).toBe('');
        expect(attachment?.apply()).toBe(true);
    }, 60_000);

    it('builds the comment token for a comment report', async () => {
        const review = main.reviews.find((item) => item.comment !== undefined);
        const comment = main.comments.find((item) => item.name === review?.comment);
        const item = vector(review?.paste ?? '');
        mount(FORM('<input type="hidden" name="comment_id" value="0190f3a2-7b1c-7d2e-8f3a-000000000001">') + island('doxland-e2e-envelope', item.armored) + island('doxland-e2e-comment', comment?.armored));
        history.replaceState(null, '', `/p/Ab3dE5gH9jK1/c/x/report#${item.fragment}`);
        bindReviewAttachment(document, workers.factory);
        need('input[data-e2e-attach-toggle]', HTMLInputElement).click();
        await until(() => need('input[name=review_token]', HTMLInputElement).value !== '');
        expect(need('input[name=review_token]', HTMLInputElement).value).toBe(review?.token);
    }, 60_000);

    it('binds the photo report hooks and asks for the reported photo only', async () => {
        const item = vector('key_one_byte');
        const att = '0123456789abcdef0123456789abcdef';
        const cap = 'C'.repeat(72);
        mount(
            `<form method="post" action="/p/Ab3dE5gH9jK1/report/photo/${att}" class="form" data-keep-fragment><input type="hidden" name="review_token" value="" data-photo-review-token><div class="e2e-attach" data-photo-attach data-att="${att}" hidden><input type="checkbox" checked data-photo-attach-toggle><p class="hint" data-photo-attach-status></p></div><button type="submit">[ report ]</button></form>` +
                island('doxland-e2e-envelope', item.armored) +
                island('doxland-photos', { world: 'e2e', manifest: 'AAAA', slots: [{ att: 'f'.repeat(32), position: 0, variants: { display: { cap: 'D'.repeat(72), len: 4096 } } }, { att, position: 1, variants: { display: { cap, len: 4096 } } }] }),
        );
        history.replaceState(null, '', `/p/Ab3dE5gH9jK1/report/photo/${att}#${item.fragment}`);
        const attachment = bindReviewAttachment(document, workers.factory);
        expect(attachment).not.toBeNull();
        expect(need('[data-photo-attach]', HTMLElement).hidden).toBe(false);
        expect(need('input[data-photo-attach-toggle]', HTMLInputElement).checked).toBe(true);
        await until(() => fetchSpy.mock.calls.length > 0);
        expect(String(fetchSpy.mock.calls[0]?.[0])).toContain(`/e/${cap}`);
        await until(() => !need('input[data-photo-attach-toggle]', HTMLInputElement).checked);
        expect(need('input[name=review_token]', HTMLInputElement).value).toBe('');
        expect(need('[data-photo-attach-status]', HTMLElement).textContent).not.toBe('');
    }, 60_000);

    it('holds the report until the token is ready and never attaches without the key', async () => {
        const item = vector('key_one_byte');
        mount(FORM('') + island('doxland-e2e-envelope', item.armored));
        history.replaceState(null, '', '/p/Ab3dE5gH9jK1/report');
        const attachment = bindReviewAttachment(document, workers.factory);
        need('input[data-e2e-attach-toggle]', HTMLInputElement).click();
        expect(need('input[data-e2e-attach-toggle]', HTMLInputElement).checked).toBe(false);
        expect(need('[data-e2e-attach-status]', HTMLElement).textContent).toContain('the full link');
        expect(attachment?.ready()).toBe(true);
        expect(workers.requests).toEqual([]);
    });

    it('waits for a token being built before the form is sent', async () => {
        const item = vector('key_one_byte');
        mount(FORM('') + island('doxland-e2e-envelope', item.armored));
        history.replaceState(null, '', `/p/Ab3dE5gH9jK1/report#${item.fragment}`);
        const form = need('form', HTMLFormElement);
        const attachment = bindReviewAttachment(document, workers.factory);
        const sent: (string | null)[] = [];
        form.addEventListener('submit', (event) => {
            if (!event.defaultPrevented) {
                sent.push(String(new FormData(form).get('review_token')));
                event.preventDefault();
            }
        });
        need('input[data-e2e-attach-toggle]', HTMLInputElement).click();
        expect(attachment?.ready()).toBe(false);
        gateFor(form);
        form.requestSubmit();
        await until(() => sent.length > 0);
        expect(sent[0]).toMatch(/^[A-Za-z0-9_-]{178}$/);
    }, 60_000);
});

describe('moderator review', () => {
    it('opens the reported revision with the token only after the click', async () => {
        const review = main.reviews.find((item) => item.comment === undefined);
        const item = vector(review?.paste ?? '');
        mount(
            '<div data-e2e-review><p data-e2e-review-status></p><button type="button" data-e2e-review-open hidden>[ decrypt for review ]</button><bdi data-e2e-review-title></bdi><p data-e2e-review-meta hidden></p><table class="paste-code" id="e2e-review-code" hidden></table></div>' +
                island('doxland-review-token', review?.token) +
                island('doxland-review-envelope', item.armored),
        );
        const settled = bindModeratorReview(document, workers.factory);
        expect(workers.requests).toEqual([]);
        const button = need('button[data-e2e-review-open]', HTMLButtonElement);
        expect(button.hidden).toBe(false);
        button.click();
        await settled;
        expect(need('#e2e-review-code', HTMLTableElement).hidden).toBe(false);
        expect(need('[data-e2e-review-status]', HTMLElement).textContent).toContain('the reporter attached');
        expect(need('[data-e2e-review]', HTMLElement).textContent).not.toContain(review?.token ?? 'x');
        dispatchEvent(new Event('pagehide'));
        expect(need('#e2e-review-code', HTMLTableElement).rows.length).toBe(0);
    });

    it('opens a reported comment and refuses a token for another revision', async () => {
        const review = main.reviews.find((item) => item.comment !== undefined);
        const comment = main.comments.find((item) => item.name === review?.comment);
        mount('<div data-e2e-review><p data-e2e-review-status></p><div class="comment-body" data-e2e-review-comment hidden></div></div>' + island('doxland-review-token', review?.token) + island('doxland-review-comment', comment?.armored));
        await bindModeratorReview(document, workers.factory);
        expect(need('[data-e2e-review-comment]', HTMLElement).textContent).toBe(review?.expected);
        const paste = main.reviews.find((item) => item.comment === undefined);
        mount('<div data-e2e-review><p data-e2e-review-status></p><table class="paste-code" hidden></table></div>' + island('doxland-review-token', paste?.token) + island('doxland-review-envelope', vector('key_revision_1').armored));
        await bindModeratorReview(document, workers.factory);
        expect(need('[data-e2e-review-status]', HTMLElement).textContent).toContain('does not open');
        expect(need('table.paste-code', HTMLTableElement).hidden).toBe(true);
    });
});

describe('diff model and rendering', () => {
    it('validates the Diff JSON strictly', () => {
        expect(parseDiff(JSON.stringify(SAMPLE_DIFF), 2, 3)).not.toBeNull();
        const bad: unknown[] = [
            { ...SAMPLE_DIFF, from: 3 },
            { ...SAMPLE_DIFF, extra: 1 },
            { ...SAMPLE_DIFF, mode: 'words' },
            { ...SAMPLE_DIFF, identical: true },
            { ...SAMPLE_DIFF, hunks: [{ ...SAMPLE_DIFF.hunks[0], lines: [['eq', 1, 1, [['t', 'a\nb']], false]] }] },
            { ...SAMPLE_DIFF, hunks: [{ ...SAMPLE_DIFF.hunks[0], lines: [['del', 1, 1, [['t', 'a']], false]] }] },
            { ...SAMPLE_DIFF, hunks: [{ ...SAMPLE_DIFF.hunks[0], lines: [['eq', 1, 1, [['a', 'a']], false]] }] },
            { ...SAMPLE_DIFF, hunks: [{ ...SAMPLE_DIFF.hunks[0], lines: [['ins', null, 1, [['x', 'a']], false]] }] },
            { ...SAMPLE_DIFF, hunks: [{ ...SAMPLE_DIFF.hunks[0], lines: Array.from({ length: 5001 }, () => ['eq', 1, 1, [['t', 'a']], false]) }] },
            { ...SAMPLE_DIFF, hunks: [{ ...SAMPLE_DIFF.hunks[0], lines: [['eq', 1, 1, Array.from({ length: 65 }, () => ['t', 'a']), false]] }] },
            { ...SAMPLE_DIFF, stats: { added: -1, removed: 0, unchanged: 0 } },
        ];
        for (const value of bad) {
            expect(parseDiff(JSON.stringify(value), 2, 3), JSON.stringify(value).slice(0, 120)).toBeNull();
        }
        expect(parseDiff('{', 2, 3)).toBeNull();
        expect(parseDiff('x'.repeat(16_777_217), 2, 3)).toBeNull();
    });

    it('renders the same split and unified tables as the server view with markers and escaped text', () => {
        const diff = parseDiff(JSON.stringify(SAMPLE_DIFF), 2, 3);
        if (diff === null) {
            throw new Error('diff refused');
        }
        mount('<p data-diff-status>x</p><div class="diff" data-diff-target></div>');
        const target = need('[data-diff-target]', HTMLElement);
        renderDiff(target, diff);
        const unified = need('.diff-unified table.paste-diff', HTMLTableElement);
        expect(unified.getAttribute('dir')).toBe('ltr');
        expect(Array.from(unified.rows, (row) => row.className)).toEqual(['d-hunk', 'd-eq', 'd-del', 'd-ins', 'd-ins', 'd-eq']);
        expect(unified.rows[0]?.textContent).toBe('@@ -10,4 +10,5 @@');
        expect(unified.rows[2]?.querySelector('del')?.textContent).toBe('8080');
        expect(unified.rows[3]?.querySelector('ins')?.textContent).toBe('127.0.0.1:8080');
        expect(unified.rows[3]?.querySelector('.t-cc')?.textContent).toBe('[U+202E]');
        expect(unified.rows[4]?.querySelector('.d-cut')?.textContent).toBe('…');
        expect(Array.from(unified.rows[2]?.cells ?? [], (cell) => cell.className)).toEqual(['dn', 'dn', 'ds', 'dc']);
        const split = need('.diff-split table.paste-diff-split', HTMLTableElement);
        expect(Array.from(split.rows, (row) => row.className)).toEqual(['d-hunk', 'd-row', 'd-row', 'd-row', 'd-row']);
        expect(Array.from(split.rows[3]?.cells ?? [], (cell) => cell.className)).toEqual(['dn d-none', 'dc d-none', 'dn', 'dc d-ins']);
        expect(document.querySelector('.diff-stats')?.textContent).toBe('2 lines added · 1 line removed · 45 lines unchanged');
        expect(document.body.innerHTML).not.toContain('<script');
        renderDiff(target, diff);
        expect(document.querySelectorAll('.diff-stats').length).toBe(1);
    });

    it('pairs deletions with insertions like the server', () => {
        const diff = parseDiff(JSON.stringify(SAMPLE_DIFF), 2, 3);
        const rows = pairs(diff?.hunks[0]?.lines ?? []);
        expect(rows.map(([a, b]) => [a?.kind ?? null, b?.kind ?? null])).toEqual([
            ['eq', 'eq'],
            ['del', 'ins'],
            [null, 'ins'],
            ['eq', 'eq'],
        ]);
    });

    it('reads diff paths and worker replies strictly', () => {
        expect(diffPath('/p/Ab3dE5gH9jK1/diff/2/3')).toEqual({ from: 2, to: 3 });
        expect(diffPath('/p/Ab3dE5gH9jK1/diff/3/2')).toBeNull();
        expect(diffPath('/p/Ab3dE5gH9jK1/diff/0/2')).toBeNull();
        expect(readDiffReply({ type: 'diff', json: JSON.stringify(SAMPLE_DIFF) }, 2, 3)?.kind).toBe('result');
        expect(readDiffReply({ type: 'diff', json: JSON.stringify(SAMPLE_DIFF), extra: 1 }, 2, 3)).toBeNull();
        expect(readDiffReply({ type: 'failed', error: 'unavailable', field: null, pin: false }, 2, 3)?.kind).toBe('failed');
        expect(readDiffReply('x', 2, 3)).toBeNull();
    });

    it('decrypts both revisions in the crypto worker and diffs them in the text worker', async () => {
        const older = vector('key_unicode');
        const newer = vector('key_revision_1');
        const diffs: unknown[] = [];
        const text: WorkerFactory = async () => {
            const listeners: ((event: Event) => void)[] = [];
            const worker: WorkerLike = {
                postMessage(message) {
                    diffs.push(message);
                    setTimeout(() => {
                        for (const listener of listeners) {
                            listener(new MessageEvent('message', { data: { type: 'diff', json: JSON.stringify({ ...SAMPLE_DIFF, from: 1, to: 2 }) } }));
                        }
                    }, 0);
                },
                terminate() {},
                addEventListener(type, listener) {
                    if (type === 'message') {
                        listeners.push(listener);
                    }
                },
            };
            return worker;
        };
        mount('<p><bdi data-e2e-title>encrypted paste</bdi></p><p data-diff-status>[*] encrypted</p><form data-e2e-unlock hidden><input type="password"></form><div class="diff" data-diff-target></div>' + island('doxland-e2e-envelope-a', older.armored) + island('doxland-e2e-envelope-b', newer.armored));
        history.replaceState(null, '', `/p/Ab3dE5gH9jK1/diff/1/2#${older.fragment}`);
        await bindEncryptedDiff(document, { e2e: workers.factory, text });
        expect(diffs).toHaveLength(1);
        const request = diffs[0] as { old: string; new: string; from: number; to: number };
        expect(request.old).toBe(older.content);
        expect(request.new).toBe(newer.content);
        expect([request.from, request.to]).toEqual([1, 2]);
        expect(document.querySelector('table.paste-diff')).not.toBeNull();
        expect(need('[data-e2e-title]', HTMLElement).textContent).toBe(newer.expected.title === '' ? 'untitled' : newer.expected.title);
    });
});

describe('client QR of encrypted links', () => {
    const PAGE = '<code id="share-url" data-qr-url>https://doxland.test/p/Ab3dE5gH9jK1</code><div data-qr-client data-paste-id="Ab3dE5gH9jK1"><p data-qr-status></p><div data-qr-codes hidden><pre class="qr" data-qr-unicode></pre><pre class="qr" data-qr-ascii></pre></div><button type="button" data-qr-download hidden>[ download svg ]</button></div>';

    it('encodes only the secret item, writes text only and never sends anything', () => {
        const key = vector('key_unicode').fragment;
        expect(shareUrl('https://doxland.test', 'Ab3dE5gH9jK1', `L3&${key}&h2=qq3xTVQndg992FjDceNV13t4K3UI_nAMG-MBuStfgT0&hide`)).toBe(`https://doxland.test/p/Ab3dE5gH9jK1#${key}`);
        mount(PAGE);
        setHash(`#${key}&L2`);
        const created: string[] = [];
        vi.spyOn(URL, 'createObjectURL').mockImplementation(() => {
            created.push('blob');
            return 'blob:https://doxland.test/x';
        });
        const revoke = vi.spyOn(URL, 'revokeObjectURL').mockImplementation(() => undefined);
        expect(bindQrClient(document)).toBe(true);
        const url = `${location.origin}/p/Ab3dE5gH9jK1#${key}`;
        const code = encodeQr(url);
        expect(need('[data-qr-unicode]', HTMLElement).textContent).toBe(qrUnicode(code));
        expect(need('[data-qr-ascii]', HTMLElement).textContent).toBe(qrAscii(code));
        expect(need('[data-qr-codes]', HTMLElement).hidden).toBe(false);
        expect(need('#share-url', HTMLElement).textContent).toBe(url);
        expect(document.querySelectorAll('pre.qr *').length).toBe(0);
        need('button[data-qr-download]', HTMLButtonElement).click();
        expect(created).toEqual(['blob']);
        expect(fetchSpy).not.toHaveBeenCalled();
        return until(() => revoke.mock.calls.length > 0);
    });

    it('keeps the page in its no-key state without a secret', () => {
        mount(PAGE);
        setHash('#L1');
        expect(bindQrClient(document)).toBe(true);
        expect(need('[data-qr-codes]', HTMLElement).hidden).toBe(true);
        expect(need('[data-qr-status]', HTMLElement).textContent).toContain('needs the key from the link');
    });

    it('encodes the committed vectors through the same encoder', () => {
        const sample = qrVectors.cases.find((item) => item.text.includes('#k2='));
        expect(sample).toBeDefined();
        expect(encodeQr(sample?.text ?? '').rows).toEqual(sample?.matrix);
    });
});
