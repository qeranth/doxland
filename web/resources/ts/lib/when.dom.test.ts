import { describe, expect, it } from 'vitest';

import { installCatalog } from '../test/catalog';
import { mount, need } from '../test/dom';
import { dateText, exactText, parseWhen, relativeText, renderWhen, setExact } from './when';

const NOW = new Date('2026-11-04T12:00:00Z');

function ago(ms: number): Date {
    return new Date(NOW.getTime() - ms);
}

function ahead(ms: number): Date {
    return new Date(NOW.getTime() + ms);
}

const MINUTE = 60_000;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;

describe('relative times', () => {
    it('follows the thresholds for past times', () => {
        expect(relativeText(ago(0), NOW, false)).toBe('just now');
        expect(relativeText(ago(44_999), NOW, false)).toBe('just now');
        expect(relativeText(ago(45_000), NOW, false)).toBe('1 minute ago');
        expect(relativeText(ago(44 * MINUTE + 59_000), NOW, false)).toBe('44 minutes ago');
        expect(relativeText(ago(45 * MINUTE), NOW, false)).toBe('1 hour ago');
        expect(relativeText(ago(2 * HOUR + 10 * MINUTE), NOW, false)).toBe('2 hours ago');
        expect(relativeText(ago(22 * HOUR), NOW, false)).toBe('yesterday');
        expect(relativeText(ago(47 * HOUR), NOW, false)).toBe('yesterday');
        expect(relativeText(ago(48 * HOUR), NOW, false)).toBe('2 days ago');
        expect(relativeText(ago(6 * DAY + 23 * HOUR), NOW, false)).toBe('6 days ago');
        expect(relativeText(new Date('2026-10-02T12:00:00Z'), NOW, false)).toBe(dateText(new Date('2026-10-02T12:00:00Z'), NOW));
        expect(dateText(new Date('2026-10-02T12:00:00Z'), NOW)).not.toContain('2026');
        expect(dateText(new Date('2025-10-02T12:00:00Z'), NOW)).toContain('2025');
        expect(relativeText(ahead(5 * MINUTE), NOW, false)).toBe('just now');
    });

    it('follows the thresholds for future times', () => {
        expect(relativeText(ahead(10_000), NOW, true)).toBe('in 1 minute');
        expect(relativeText(ahead(30 * MINUTE), NOW, true)).toBe('in 30 minutes');
        expect(relativeText(ahead(3 * HOUR), NOW, true)).toBe('in 3 hours');
        expect(relativeText(ahead(5 * DAY), NOW, true)).toBe('in 5 days');
        expect(relativeText(ahead(30 * DAY), NOW, true)).toBe('in 30 days');
        expect(relativeText(ahead(31 * DAY), NOW, true)).toBe(dateText(ahead(31 * DAY), NOW));
        expect(relativeText(ago(HOUR), NOW, true)).toBe('in 1 minute');
    });

    it('speaks the page language', () => {
        installCatalog('tr');
        expect(relativeText(ago(3 * HOUR), NOW, false)).toBe('3 saat önce');
        expect(relativeText(ago(30 * HOUR), NOW, false)).toBe('dün');
        expect(relativeText(ahead(2 * DAY), NOW, true)).toBe('2 gün sonra');
    });

    it('reads only full RFC 3339 times', () => {
        expect(parseWhen('2026-11-04T10:00:00Z')?.toISOString()).toBe('2026-11-04T10:00:00.000Z');
        expect(parseWhen('2026-11-04T10:00:00.123456+03:00')?.toISOString()).toBe('2026-11-04T07:00:00.123Z');
        for (const bad of [null, '', 'yesterday', '2026-11-04', '2026-11-04 10:00:00Z', '2026-13-40T99:99:99Z', '2026-11-04T10:00:00Z<b>']) {
            expect(parseWhen(bad), String(bad)).toBeNull();
        }
    });
});

describe('time elements', () => {
    it('rewrites the title to local time and the relative text in place', () => {
        mount(
            '<time datetime="2026-11-04T09:00:00Z" title="4 Nov 2026, 09:00 UTC" data-when="past"><span class="when">3 hours ago</span></time>' +
                '<time id="b" datetime="2026-11-05T12:00:00Z" title="x" data-when="future">in 1 day</time>' +
                '<time id="c" datetime="garbage" title="kept" data-when="past">kept</time>',
        );
        renderWhen(document, NOW);
        const first = need('time', HTMLElement);
        expect(first.title).toBe(exactText(new Date('2026-11-04T09:00:00Z')));
        expect(first.title).not.toContain('UTC');
        expect(need('time span.when', HTMLElement).textContent).toBe('3 hours ago');
        expect(need('#b', HTMLElement).textContent).toBe('in 1 day');
        expect(need('#c', HTMLElement).title).toBe('kept');
        renderWhen(document, new Date(NOW.getTime() + HOUR));
        expect(need('time span.when', HTMLElement).textContent).toBe('4 hours ago');
    });

    it('writes the exact time where the tooltip keeps it', () => {
        mount('<time datetime="2026-11-04T09:00:00Z" data-when="past" data-tip-text="old"></time>');
        const node = need('time', HTMLElement);
        setExact(node, 'new text');
        expect(node.dataset['tipText']).toBe('new text');
        expect(node.hasAttribute('title')).toBe(false);
    });
});
