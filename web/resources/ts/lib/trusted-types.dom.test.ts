import { describe, expect, it, vi } from 'vitest';

import { validateScriptUrl } from './trusted-types';

describe('validateScriptUrl', () => {
    const origin = 'https://doxland.example';

    it('accepts built assets on the same origin', () => {
        expect(validateScriptUrl('/build/assets/pow.worker-CJ6sjzLb.js', origin)).toBe('https://doxland.example/build/assets/pow.worker-CJ6sjzLb.js');
        expect(validateScriptUrl('https://doxland.example/build/assets/x_1-A.js', origin)).toBe('https://doxland.example/build/assets/x_1-A.js');
    });

    it('rejects everything else', () => {
        const bad = [
            'https://evil.example/build/assets/x.js',
            '//evil.example/build/assets/x.js',
            'http://doxland.example/build/assets/x.js',
            'javascript:alert(1)',
            'data:text/javascript,alert(1)',
            'blob:https://doxland.example/0000',
            '/build/assets/x.js?v=1',
            '/build/assets/x.js#y',
            '/build/assets/../x.js',
            '/build/assets/%2e%2e/x.js',
            '/build/assets/sub/x.js',
            '/build/x.js',
            '/build/assets/x.mjs',
            'https://user:pass@doxland.example/build/assets/x.js',
        ];
        for (const url of bad) {
            expect(() => validateScriptUrl(url, origin), url).toThrow(TypeError);
        }
    });
});

describe('policy installation', () => {
    it('creates the doxland policy once and routes worker URLs through it', async () => {
        const created: string[] = [];
        const createPolicy = vi.fn((name: string, rules: { createScriptURL(input: string): string }) => {
            created.push(name);
            return { createScriptURL: (input: string) => ({ value: rules.createScriptURL(input), toString: () => rules.createScriptURL(input) }) };
        });
        vi.stubGlobal('trustedTypes', { createPolicy });
        vi.resetModules();
        const tt = await import('./trusted-types');
        tt.installPolicy();
        tt.installPolicy();
        const url = tt.trustedScriptUrl('/build/assets/pow.worker-A.js');
        expect(created).toEqual(['doxland']);
        expect(String(url)).toBe(`${location.origin}/build/assets/pow.worker-A.js`);
        expect(() => tt.trustedScriptUrl('https://evil.example/build/assets/x.js')).toThrow(TypeError);
    });

    it('fails closed when Trusted Types exist but the policy cannot be created', async () => {
        vi.stubGlobal('trustedTypes', {
            createPolicy: () => {
                throw new TypeError('policy name not allowed');
            },
        });
        vi.resetModules();
        const tt = await import('./trusted-types');
        expect(() => tt.trustedScriptUrl('/build/assets/pow.worker-A.js')).toThrow(TypeError);
    });

    it('validates plain strings when the browser has no Trusted Types', async () => {
        vi.stubGlobal('trustedTypes', undefined);
        vi.resetModules();
        const tt = await import('./trusted-types');
        expect(tt.trustedScriptUrl('/build/assets/a.js')).toBe(`${location.origin}/build/assets/a.js`);
        expect(() => tt.trustedScriptUrl('/elsewhere.js')).toThrow(TypeError);
    });
});
