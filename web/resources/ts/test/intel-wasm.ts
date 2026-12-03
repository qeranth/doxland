import { readFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { analyze_json, detect_syntax_json, initSync } from 'virtual:doxland-intel-glue';

import { parseIntelRequest, runIntel, INPUT_FAILED } from '../lib/intel-protocol';
import { scriptedWorkers, type ScriptedWorkers } from './intel-fake';

const HERE = dirname(fileURLToPath(import.meta.url));
let loaded = false;

export function loadIntelWasm(): void {
    if (!loaded) {
        initSync({ module: readFileSync(resolve(HERE, '../../wasm/intel/doxland_intel_bg.wasm')) });
        loaded = true;
    }
}

export const engine = { analyze_json, detect_syntax_json };

export function inProcessIntel(attempts = 8): ScriptedWorkers {
    loadIntelWasm();
    return scriptedWorkers(
        Array.from({ length: attempts }, () => (request: unknown) => {
            const parsed = parseIntelRequest(request);
            return parsed === null ? INPUT_FAILED : runIntel(engine, parsed);
        }),
    );
}
