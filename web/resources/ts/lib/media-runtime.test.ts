import { describe, expect, it, vi } from 'vitest';

import { REQUEST_HEAD } from './media-frame';
import { checkModule, instantiateMedia, MediaRuntimeError, runJob, sealGlobals, SEALED_GLOBALS, type MediaExports } from './media-runtime';

const HEADER = [0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00];

function text(name: string): number[] {
    return [name.length, ...new TextEncoder().encode(name)];
}

function section(id: number, content: number[]): number[] {
    return [id, content.length, ...content];
}

const ECHO_MODULE = Uint8Array.from([
    ...HEADER,
    ...section(1, [0x04, 0x60, 0x01, 0x7f, 0x01, 0x7f, 0x60, 0x02, 0x7f, 0x7f, 0x01, 0x7f, 0x60, 0x00, 0x01, 0x7f, 0x60, 0x00, 0x00]),
    ...section(3, [0x04, 0x00, 0x01, 0x02, 0x03]),
    ...section(5, [0x01, 0x00, 0x01]),
    ...section(7, [0x05, ...text('memory'), 0x02, 0x00, ...text('dx_alloc'), 0x00, 0x00, ...text('dx_run'), 0x00, 0x01, ...text('dx_out'), 0x00, 0x02, ...text('dx_reset'), 0x00, 0x03]),
    ...section(10, [0x04, 0x05, 0x00, 0x41, 0x80, 0x08, 0x0b, 0x04, 0x00, 0x20, 0x01, 0x0b, 0x05, 0x00, 0x41, 0x80, 0x08, 0x0b, 0x02, 0x00, 0x0b]),
]);

const IMPORTING_MODULE = Uint8Array.from([...HEADER, ...section(1, [0x01, 0x60, 0x00, 0x00]), ...section(2, [0x01, ...text('a'), ...text('b'), 0x00, 0x00])]);

function frame(length: number): Uint8Array {
    return Uint8Array.from({ length: REQUEST_HEAD + length }, (_, index) => index % 251);
}

function fakeExports(overrides: Partial<MediaExports> = {}): MediaExports & { readonly resets: () => number } {
    const memory = new WebAssembly.Memory({ initial: 1 });
    let resets = 0;
    return {
        memory,
        dx_alloc: () => 64,
        dx_run: (_pointer: number, length: number) => length,
        dx_out: () => 64,
        dx_reset: () => {
            resets += 1;
        },
        ...overrides,
        resets: () => resets,
    };
}

describe('media runtime', () => {
    it('instantiates a module with exactly the five exports and no imports, and runs a job through its memory', async () => {
        const media = await instantiateMedia(ECHO_MODULE.slice().buffer);
        const request = frame(100);
        expect([...runJob(media, request)]).toEqual([...request]);
        await expect(instantiateMedia(IMPORTING_MODULE.slice().buffer)).rejects.toBeInstanceOf(MediaRuntimeError);
        await expect(instantiateMedia(Uint8Array.from(HEADER).buffer)).rejects.toBeInstanceOf(MediaRuntimeError);
        await expect(instantiateMedia(new ArrayBuffer(0))).rejects.toBeInstanceOf(MediaRuntimeError);
        await expect(instantiateMedia(Uint8Array.of(1, 2, 3).buffer)).rejects.toBeInstanceOf(MediaRuntimeError);
        expect(() => checkModule(new WebAssembly.Module(IMPORTING_MODULE))).toThrow(MediaRuntimeError);
    });

    it('reports a failed allocation as memory and resets the module after every job', () => {
        const failing = fakeExports({ dx_alloc: () => 0 });
        expect(() => runJob(failing, frame(10))).toThrow(expect.objectContaining({ status: 'memory' }));
        expect(failing.resets()).toBe(1);
        const ok = fakeExports();
        runJob(ok, frame(10));
        expect(ok.resets()).toBe(1);
    });

    it('refuses answers that point outside the module memory or are empty', () => {
        expect(() => runJob(fakeExports({ dx_run: () => 0 }), frame(10))).toThrow(expect.objectContaining({ status: 'worker' }));
        expect(() => runJob(fakeExports({ dx_out: () => 65_530 }), frame(10))).toThrow(expect.objectContaining({ status: 'worker' }));
        expect(() => runJob(fakeExports({ dx_alloc: () => 65_530 }), frame(10))).toThrow(expect.objectContaining({ status: 'worker' }));
        expect(() => runJob(fakeExports({ dx_run: () => -1 }), frame(10))).toThrow(expect.objectContaining({ status: 'worker' }));
        expect(() => runJob(fakeExports(), new Uint8Array(4))).toThrow(MediaRuntimeError);
        const throwing = fakeExports({
            dx_run: () => {
                throw new WebAssembly.RuntimeError('unreachable');
            },
        });
        expect(() => runJob(throwing, frame(10))).toThrow(expect.objectContaining({ status: 'worker' }));
        expect(throwing.resets()).toBe(1);
    });

    it('removes network and storage from the worker scope', () => {
        const scope: Record<string, unknown> = Object.fromEntries(SEALED_GLOBALS.map((name) => [name, vi.fn()]));
        sealGlobals(scope);
        for (const name of SEALED_GLOBALS) {
            expect(scope[name], name).toBeUndefined();
        }
        expect(() => {
            scope['fetch'] = vi.fn();
        }).toThrow();
    });
});
