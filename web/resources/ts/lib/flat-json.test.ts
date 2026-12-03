import { describe, expect, it } from 'vitest';

import { parseFlatObject, type FlatLimits } from './flat-json';

const LIMITS: FlatLimits = { maxChars: 2048, maxMembers: 10, key: /^[a-z_]{1,32}$/, maxStringBytes: 512, maxIntegerDigits: 16 };

function parsed(source: string, limits: FlatLimits = LIMITS): Record<string, string> | null {
    const result = parseFlatObject(source, limits);
    if (result === null) {
        return null;
    }
    const out: Record<string, string> = {};
    for (const [key, value] of result) {
        out[key] = `${value.kind}:${value.text}`;
    }
    return out;
}

describe('flat JSON objects', () => {
    it('reads strings and integers and keeps the exact integer text', () => {
        expect(parsed('{"id":9007199254740993,"first_name":"Ada","auth_date":1793482973,"hash":"ab"}')).toEqual({
            id: 'integer:9007199254740993',
            first_name: 'string:Ada',
            auth_date: 'integer:1793482973',
            hash: 'string:ab',
        });
        expect(parsed(' \t\r\n{ "a" : 0 , "b":"" }\n')).toEqual({ a: 'integer:0', b: 'string:' });
        expect(parsed('{}')).toEqual({});
    });

    it('decodes every JSON escape and astral characters', () => {
        expect(parsed('{"a":"\\"\\\\\\/\\b\\f\\n\\r\\t","b":"\\u00e7\\uD83D\\uDE00","c":"şğ😀"}')).toEqual({ a: 'string:"\\/\b\f\n\r\t', b: 'string:ç😀', c: 'string:şğ😀' });
    });

    it('refuses everything outside the flat grammar', () => {
        const hostile = [
            '',
            '[]',
            'null',
            '"a"',
            '{"a":1,}',
            '{,"a":1}',
            '{"a":1 "b":2}',
            '{"a":1}x',
            '{"a":1}{"b":2}',
            '{"a":{"b":1}}',
            '{"a":[1]}',
            '{"a":true}',
            '{"a":false}',
            '{"a":null}',
            '{"a":1.5}',
            '{"a":1e3}',
            '{"a":1E3}',
            '{"a":-1}',
            '{"a":+1}',
            '{"a":01}',
            '{"a":00}',
            '{"a":12345678901234567}',
            '{"a":"x}',
            '{"a":"\u0001"}',
            '{"a":"\n"}',
            '{"a":"\\x41"}',
            '{"a":"\\u12"}',
            '{"a":"\\uZZZZ"}',
            '{"a":"\\uD83D"}',
            '{"a":"\\uDE00x"}',
            '{"a":"\\u0000"}',
            "{'a':1}",
            '{a:1}',
            '{"a" 1}',
            '{"A":1}',
            '{"a-b":1}',
            '{"":1}',
            `{"${'a'.repeat(33)}":1}`,
            '{"a":1,"a":2}',
            '{"__proto__":1,"__proto__":2}',
            `{"a":"${'x'.repeat(513)}"}`,
            `{"a":"${'ş'.repeat(257)}"}`,
        ];
        for (const source of hostile) {
            expect(parseFlatObject(source, LIMITS), JSON.stringify(source)).toBeNull();
        }
    });

    it('enforces the member, size and length limits', () => {
        const members = (count: number): string => `{${Array.from({ length: count }, (_, i) => `"k_${'abcdefghijklmnop'.charAt(i)}":${i}`).join(',')}}`;
        expect(parseFlatObject(members(10), LIMITS)?.size).toBe(10);
        expect(parseFlatObject(members(11), LIMITS)).toBeNull();
        expect(parsed(`{"a":"${'x'.repeat(512)}"}`)).not.toBeNull();
        expect(parsed(`{"a":"${'ş'.repeat(256)}"}`)).not.toBeNull();
        expect(parseFlatObject(`{"a":"${'x'.repeat(2050)}"}`, { ...LIMITS, maxStringBytes: 4096 })).toBeNull();
        expect(parseFlatObject('{"a":123}', { ...LIMITS, maxIntegerDigits: 2 })).toBeNull();
        expect(parseFlatObject('{"a":12}', { ...LIMITS, maxIntegerDigits: 2 })?.get('a')).toEqual({ kind: 'integer', text: '12' });
    });

    it('keeps inherited property names as plain keys without touching prototypes', () => {
        const result = parseFlatObject('{"__proto__":"x","constructor":"y"}', LIMITS);
        expect(result?.get('__proto__')).toEqual({ kind: 'string', text: 'x' });
        expect(result?.get('constructor')).toEqual({ kind: 'string', text: 'y' });
        expect(Object.prototype).not.toHaveProperty('x');
    });
});
