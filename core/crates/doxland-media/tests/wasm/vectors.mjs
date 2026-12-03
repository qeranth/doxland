import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';

const [modulePath, vectorsPath] = process.argv.slice(2);
if (!modulePath || !vectorsPath) {
    throw new Error('usage: node vectors.mjs doxland_media.wasm media-v1.json');
}
const module = new WebAssembly.Module(readFileSync(modulePath));
if (WebAssembly.Module.imports(module).length !== 0) {
    throw new Error('the media module must not import anything');
}
const names = WebAssembly.Module.exports(module).map((item) => item.name).sort().join(',');
if (names !== 'dx_alloc,dx_out,dx_reset,dx_run,memory') {
    throw new Error(`unexpected exports: ${names}`);
}
const instance = new WebAssembly.Instance(module, {});
const { memory, dx_alloc: alloc, dx_run: run, dx_out: out, dx_reset: reset } = instance.exports;

function call(request) {
    const at = alloc(request.length);
    if (at === 0) {
        throw new Error('allocation refused');
    }
    new Uint8Array(memory.buffer, at, request.length).set(request);
    const length = run(at, request.length);
    const response = new Uint8Array(memory.buffer, out(), length).slice();
    reset();
    return response;
}

const vectors = JSON.parse(readFileSync(vectorsPath, 'utf8'));
let failures = 0;
for (const item of [...vectors.cases, ...vectors.refusals]) {
    const response = call(Buffer.from(item.request, 'base64'));
    const digest = createHash('sha256').update(response).digest('hex');
    if (digest !== item.expect.response_sha256 || response.length !== item.expect.response_len) {
        failures += 1;
        console.error(`mismatch: ${item.name}`);
    }
}
const short = call(new Uint8Array(3));
if (short.length !== 6 || short[5] !== 8) {
    failures += 1;
    console.error('a short frame was not refused with options');
}
if (alloc(0) !== 0 || alloc(0xffffffff) !== 0) {
    failures += 1;
    console.error('the allocator accepted an impossible size');
}
const at = alloc(8);
if (run(at + 1, 8) !== 6) {
    failures += 1;
    console.error('a foreign pointer was not refused');
}
reset();
if (failures > 0) {
    process.exitCode = 1;
} else {
    console.log(`${vectors.cases.length + vectors.refusals.length} vectors reproduced byte for byte`);
}
