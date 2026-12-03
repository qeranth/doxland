import { MEDIA_MAX_INPUT, REQUEST_HEAD } from './media-frame';

export const MEDIA_EXPORTS = ['dx_alloc', 'dx_out', 'dx_reset', 'dx_run', 'memory'] as const;
export const MAX_RESPONSE_BYTES = 33_554_432;
export const MAX_MODULE_BYTES = 8_388_608;

export interface MediaExports {
    readonly memory: WebAssembly.Memory;
    readonly dx_alloc: (length: number) => number;
    readonly dx_run: (pointer: number, length: number) => number;
    readonly dx_out: () => number;
    readonly dx_reset: () => void;
}

export class MediaRuntimeError extends Error {
    constructor(readonly status: 'memory' | 'worker') {
        super(status);
        this.name = 'MediaRuntimeError';
    }
}

export function checkModule(module: WebAssembly.Module): void {
    const imports = WebAssembly.Module.imports(module);
    const exports = WebAssembly.Module.exports(module)
        .map((item) => `${item.name}:${item.kind}`)
        .sort();
    const expected = ['dx_alloc:function', 'dx_out:function', 'dx_reset:function', 'dx_run:function', 'memory:memory'];
    if (imports.length !== 0 || exports.length !== expected.length || exports.some((item, index) => item !== expected[index])) {
        throw new MediaRuntimeError('worker');
    }
}

function exportsOf(instance: WebAssembly.Instance): MediaExports {
    const source = instance.exports;
    const memory = source['memory'];
    const alloc = source['dx_alloc'];
    const run = source['dx_run'];
    const out = source['dx_out'];
    const reset = source['dx_reset'];
    if (!(memory instanceof WebAssembly.Memory) || typeof alloc !== 'function' || typeof run !== 'function' || typeof out !== 'function' || typeof reset !== 'function') {
        throw new MediaRuntimeError('worker');
    }
    return {
        memory,
        dx_alloc: (length) => Number(Reflect.apply(alloc, undefined, [length])),
        dx_run: (pointer, length) => Number(Reflect.apply(run, undefined, [pointer, length])),
        dx_out: () => Number(Reflect.apply(out, undefined, [])),
        dx_reset: () => {
            Reflect.apply(reset, undefined, []);
        },
    };
}

export async function instantiateMedia(bytes: ArrayBuffer): Promise<MediaExports> {
    if (bytes.byteLength === 0 || bytes.byteLength > MAX_MODULE_BYTES) {
        throw new MediaRuntimeError('worker');
    }
    let module: WebAssembly.Module;
    try {
        module = await WebAssembly.compile(bytes);
    } catch {
        throw new MediaRuntimeError('worker');
    }
    checkModule(module);
    try {
        return exportsOf(await WebAssembly.instantiate(module, {}));
    } catch {
        throw new MediaRuntimeError('worker');
    }
}

function u32(value: number): boolean {
    return Number.isInteger(value) && value >= 0 && value <= 0xffff_ffff;
}

function call(media: MediaExports, frame: Uint8Array): Uint8Array<ArrayBuffer> {
    const pointer = media.dx_alloc(frame.length) >>> 0;
    if (pointer === 0) {
        throw new MediaRuntimeError('memory');
    }
    const input = new Uint8Array(media.memory.buffer);
    if (pointer + frame.length > input.length) {
        throw new MediaRuntimeError('worker');
    }
    input.set(frame, pointer);
    const length = media.dx_run(pointer, frame.length);
    if (!u32(length) || length === 0 || length > MAX_RESPONSE_BYTES) {
        throw new MediaRuntimeError('worker');
    }
    const out = media.dx_out() >>> 0;
    const memory = new Uint8Array(media.memory.buffer);
    if (out === 0 || out + length > memory.length) {
        throw new MediaRuntimeError('worker');
    }
    return memory.slice(out, out + length);
}

export function runJob(media: MediaExports, frame: Uint8Array): Uint8Array<ArrayBuffer> {
    if (frame.length < REQUEST_HEAD || frame.length > REQUEST_HEAD + MEDIA_MAX_INPUT) {
        throw new MediaRuntimeError('worker');
    }
    let response: Uint8Array<ArrayBuffer> | null = null;
    let failure: MediaRuntimeError | null = null;
    try {
        response = call(media, frame);
    } catch (error) {
        failure = error instanceof MediaRuntimeError ? error : new MediaRuntimeError('worker');
    }
    try {
        media.dx_reset();
    } catch {
        failure ??= new MediaRuntimeError('worker');
    }
    if (failure !== null || response === null) {
        throw failure ?? new MediaRuntimeError('worker');
    }
    return response;
}

export const SEALED_GLOBALS = ['fetch', 'XMLHttpRequest', 'WebSocket', 'WebTransport', 'EventSource', 'BroadcastChannel', 'importScripts', 'indexedDB', 'caches'] as const;

export function sealGlobals(scope: object): void {
    for (const name of SEALED_GLOBALS) {
        try {
            Object.defineProperty(scope, name, { value: undefined, writable: false, configurable: false });
        } catch {
            Reflect.set(scope, name, undefined);
        }
        if (Reflect.get(scope, name) !== undefined) {
            throw new MediaRuntimeError('worker');
        }
    }
}
