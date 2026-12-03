import { initSync } from '../../wasm/e2e/doxland_e2e.js';
import { E2eFailure } from '../lib/e2e-codes';
import { parseRequest } from '../lib/e2e-protocol';
import { failureMessage, runTask } from '../lib/e2e-tasks';
import { freshRandom } from '../lib/e2e-v2';
import { indexedStore } from '../lib/keyring-store';
import { parsePhotoTask, parseSessionRequest, type SessionRequest } from '../lib/photo-protocol';
import { PhotoSession } from '../lib/photo-session';
import { runPhotoTask } from '../lib/photo-tasks';
import { loadPinnedWasm } from '../lib/wasm-loader';

let started = false;
let ready: Promise<SubtleCrypto> | null = null;
let session: PhotoSession | null = null;
let sessionMode = false;
let queue: Promise<void> = Promise.resolve();

function load(): Promise<SubtleCrypto> {
    ready ??= (async () => {
        const subtle = globalThis.isSecureContext && typeof crypto.subtle === 'object' ? crypto.subtle : null;
        if (subtle === null) {
            throw new E2eFailure('unsupported');
        }
        const bytes = await loadPinnedWasm(__DOXLAND_WASM__, location.origin);
        try {
            initSync({ module: bytes });
        } catch {
            throw new E2eFailure('unsupported');
        }
        return subtle;
    })();
    return ready;
}

function sessionStep(request: Exclude<SessionRequest, { type: 'session_start' }>): void {
    queue = queue.then(async () => {
        const current = session;
        if (current === null) {
            postMessage({ type: 'session_failed', ref: request.ref, error: 'unavailable', field: null });
            return;
        }
        const outgoing = await current.handle(request);
        postMessage(outgoing.message, outgoing.transfer);
    });
}

function startSession(request: Extract<SessionRequest, { type: 'session_start' }>): void {
    queue = load().then(
        async (subtle) => {
            const created = new PhotoSession({ subtle, random: freshRandom });
            session = created;
            const outgoing = await created.start(request);
            postMessage(outgoing.message, outgoing.transfer);
        },
        () => {
            postMessage({ type: 'session_failed', ref: 0, error: 'unavailable', field: null });
        },
    );
}

addEventListener('message', (event: MessageEvent<unknown>) => {
    if (sessionMode) {
        const step = parseSessionRequest(event.data);
        if (step === null || step.type === 'session_start') {
            postMessage({ type: 'session_failed', ref: 0, error: 'unavailable', field: null });
            return;
        }
        sessionStep(step);
        return;
    }
    if (started) {
        postMessage(failureMessage(new E2eFailure('unsupported')));
        return;
    }
    started = true;
    const opening = parseSessionRequest(event.data);
    if (opening?.type === 'session_start') {
        sessionMode = true;
        startSession(opening);
        return;
    }
    const photo = parsePhotoTask(event.data);
    if (photo !== null) {
        load()
            .then((subtle) => runPhotoTask({ subtle }, photo))
            .then(
                (output) => {
                    postMessage(output.result, output.transfer);
                },
                (error: unknown) => {
                    postMessage(failureMessage(error));
                },
            );
        return;
    }
    const request = parseRequest(event.data);
    if (request === null) {
        postMessage(failureMessage(new E2eFailure('unsupported')));
        return;
    }
    load()
        .then((subtle) => runTask({ subtle, random: freshRandom, progress: (message) => postMessage(message), keys: indexedStore(indexedDB) }, request))
        .then(
            (result) => {
                postMessage(result);
            },
            (error: unknown) => {
                postMessage(failureMessage(error));
            },
        );
});
