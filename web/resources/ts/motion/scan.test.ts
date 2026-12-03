import { readdirSync, readFileSync, statSync } from 'node:fs';
import { join, relative } from 'node:path';

import { describe, expect, it } from 'vitest';

const ROOT = join(import.meta.dirname, '..');
const FORBIDDEN: readonly [string, RegExp][] = [
    ['Element.animate', /\.animate\s*\(/],
    ['startViewTransition', /startViewTransition/],
    ['transition style write', /\.style\.transition\w*\s*=|setProperty\(\s*['"]transition[\w-]*['"]|\btransitionProperty\b|\btransitionDuration\b/],
];

function modules(dir: string): string[] {
    const out: string[] = [];
    for (const name of readdirSync(dir)) {
        const path = join(dir, name);
        if (statSync(path).isDirectory()) {
            if (name !== 'node_modules') {
                out.push(...modules(path));
            }
        } else if (name.endsWith('.ts') && !name.endsWith('.test.ts') && !name.endsWith('.d.ts')) {
            out.push(path);
        }
    }
    return out;
}

describe('the motion engine owns every animation', () => {
    it('finds no Element.animate, view transition or transition style write outside motion/**', () => {
        const offenders: string[] = [];
        for (const path of modules(ROOT)) {
            const name = relative(ROOT, path);
            if (name.startsWith('motion/') || name.startsWith('test/')) {
                continue;
            }
            const source = readFileSync(path, 'utf8');
            for (const [label, pattern] of FORBIDDEN) {
                if (pattern.test(source)) {
                    offenders.push(`${name}: ${label}`);
                }
            }
        }
        expect(offenders).toEqual([]);
    });
});
