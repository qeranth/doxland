import { analyze_json, detect_syntax_json, initSync } from 'virtual:doxland-intel-glue';
import { ENGINE_FAILED, INPUT_FAILED, parseIntelRequest, runIntel } from '../lib/intel-protocol';
import { loadPinnedWasm } from '../lib/wasm-loader';

let started = false;

addEventListener('message', (event: MessageEvent<unknown>) => {
    const request = parseIntelRequest(event.data);
    if (request === null || started) {
        postMessage(INPUT_FAILED);
        return;
    }
    started = true;
    loadPinnedWasm(__DOXLAND_WASM__, location.origin).then(
        (bytes) => {
            try {
                initSync({ module: bytes });
            } catch {
                postMessage(ENGINE_FAILED);
                return;
            }
            postMessage(runIntel({ analyze_json, detect_syntax_json }, request));
        },
        () => {
            postMessage(ENGINE_FAILED);
        },
    );
});
