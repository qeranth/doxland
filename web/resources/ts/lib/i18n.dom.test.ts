import { describe, expect, it } from 'vitest';

import { installCatalog } from '../test/catalog';
import { currentLocale, formatClock, ISLAND_ID, keepLabels, t, tn } from './i18n';

function island(payload: unknown): void {
    document.getElementById(ISLAND_ID)?.remove();
    const node = document.createElement('script');
    node.type = 'application/json';
    node.id = ISLAND_ID;
    node.textContent = typeof payload === 'string' ? payload : JSON.stringify(payload);
    document.head.append(node);
}

describe('client messages', () => {
    it('reads english messages from the json island and pluralises with the locale rules', () => {
        expect(currentLocale()).toBe('en');
        expect(tn('lines', 1)).toBe('1 line');
        expect(tn('lines', 0)).toBe('0 lines');
        expect(tn('counterNear', 1234)).toBe('1,234 left');
        expect(tn('counterOver', 1)).toBe('1 too many');
        expect(tn('whenMinutesAgo', 1)).toBe('1 minute ago');
        expect(tn('whenMinutesAgo', 5)).toBe('5 minutes ago');
        expect(t('toastFollowed', { name: 'zoe_writes' })).toBe('you follow zoe_writes');
        expect(tn('remaining', 1)).toBe('1 character left');
    });

    it('keeps bracketed action labels on one line inside prose', () => {
        expect(keepLabels('use [ copy link ] or [ hide key ] now')).toBe('use [\u00a0copy\u00a0link\u00a0] or [\u00a0hide\u00a0key\u00a0] now');
        expect(keepLabels('[ ] and [x] stay')).toBe('[ ] and [x] stay');
    });

    it('formats numbers and keeps turkish units invariant', () => {
        installCatalog('tr');
        expect(currentLocale()).toBe('tr');
        expect(tn('lines', 1234)).toBe('1.234 satır');
        expect(t('newCheckRunning')).toBe('tarayıcınız kontrol ediliyor…');
    });

    it('selects every cldr category the island provides', () => {
        island({ locale: 'ar', plurals: ['zero', 'one', 'two', 'few', 'many', 'other'], messages: { lines: { zero: 'z :count', one: 'o :count', two: 't :count', few: 'f :count', many: 'm :count', other: 'x :count' } } });
        expect(tn('lines', 0)).toBe('z 0');
        expect(tn('lines', 1)).toBe('o 1');
        expect(tn('lines', 2)).toBe('t 2');
        expect(tn('lines', 3)).toBe('f 3');
        expect(tn('lines', 11)).toBe('m 11');
        expect(tn('lines', 100)).toBe('x 100');
        island({ locale: 'fa', messages: { lines: { one: ':count', other: ':count' } } });
        expect(tn('lines', 1234)).toBe('۱٬۲۳۴');
    });

    it('falls back to the other form and leaves unknown placeholders untouched', () => {
        island({ locale: 'ru', messages: { lines: { other: ':count :what' }, termOutJoined: ':date and :missing' } });
        expect(tn('lines', 5)).toBe('5 :what');
        expect(t('termOutJoined', { date: 'b' })).toBe('b and :missing');
    });

    it('fails closed on a missing, malformed or hostile island', () => {
        document.getElementById(ISLAND_ID)?.remove();
        document.documentElement.lang = 'de';
        expect(t('toastOk')).toBe('toastOk');
        expect(tn('lines', 1000)).toBe('1.000');

        island('{not json');
        expect(t('toastOk')).toBe('toastOk');

        island({ locale: 'en"><script>', messages: { toastOk: 'ok' } });
        expect(t('toastOk')).toBe('toastOk');

        island({ locale: 'en', messages: { toastOk: 7, toastSaved: { one: 'x' }, '__proto__': 'y', e2eNoKey: 'z'.repeat(5000) } });
        expect(t('toastOk')).toBe('toastOk');
        expect(t('toastSaved')).toBe('toastSaved');
        expect(t('e2eNoKey')).toBe('e2eNoKey');
        expect(Object.prototype).not.toHaveProperty('y');
    });

    it('formats countdown clocks with two-digit seconds in the locale digits', () => {
        expect(formatClock(1781)).toEqual({ minutes: '29', seconds: '41' });
        expect(formatClock(65)).toEqual({ minutes: '1', seconds: '05' });
        expect(t('orderCountdown', formatClock(3600))).toBe('60:00 left');
        expect(t('telegramCountdown', formatClock(9))).toBe('expires in 0:09');
        for (const bad of [0, -3, 1.5, Number.NaN, Number.POSITIVE_INFINITY]) {
            expect(formatClock(bad), String(bad)).toEqual({ minutes: '0', seconds: '00' });
        }
        expect(formatClock(600_000)).toEqual({ minutes: '10000', seconds: '00' });
        island({ locale: 'fa', messages: { orderCountdown: ':minutes::seconds' } });
        expect(t('orderCountdown', formatClock(65))).toBe('۱:۰۵');
        installCatalog('tr');
        expect(t('orderCountdown', formatClock(1781))).toBe('29:41 kaldı');
    });

    it('notices when the island is replaced', () => {
        expect(t('toastOk')).toBe('ok');
        island({ locale: 'en', messages: { toastOk: 'in ordnung' } });
        expect(t('toastOk')).toBe('in ordnung');
    });
});
