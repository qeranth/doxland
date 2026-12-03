import { diff_json, initSync } from 'virtual:doxland-text-glue';
import { parseDiffRequest } from '../lib/diff-model';
import { loadPinnedWasm } from '../lib/wasm-loader';

const FAILED = { type: 'failed', error: 'unavailable', field: null, pin: false } as const;
let started = false;

addEventListener('message', (event: MessageEvent<unknown>) => {
    const request = parseDiffRequest(event.data);
    if (request === null || started) {
        postMessage(FAILED);
        return;
    }
    started = true;
    loadPinnedWasm(__DOXLAND_WASM__, location.origin).then(
        (bytes) => {
            try {
                initSync({ module: bytes });
                postMessage({ type: 'diff', json: diff_json(request.old, request.new, request.from, request.to) });
            } catch {
                postMessage(FAILED);
            }
        },
        () => {
            postMessage(FAILED);
        },
    );
});
