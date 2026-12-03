import { parseMediaRequest, type MediaWorkerReply } from '../lib/media-protocol';
import { instantiateMedia, MediaRuntimeError, runJob, sealGlobals } from '../lib/media-runtime';
import { loadPinnedWasm } from '../lib/wasm-loader';

let started = false;

function reply(message: MediaWorkerReply, transfer: Transferable[] = []): void {
    postMessage(message, transfer);
}

const ready = loadPinnedWasm(__DOXLAND_WASM__, location.origin)
    .then((bytes) => instantiateMedia(bytes))
    .then((media) => {
        sealGlobals(globalThis);
        return media;
    });

ready.catch(() => undefined);

addEventListener('message', (event: MessageEvent<unknown>) => {
    const request = parseMediaRequest(event.data);
    if (request === null || started) {
        reply({ type: 'error', status: 'worker' });
        return;
    }
    started = true;
    ready.then(
        (media) => {
            const frame = runJob(media, new Uint8Array(request.frame));
            reply({ type: 'result', frame: frame.buffer }, [frame.buffer]);
        },
        () => {
            reply({ type: 'error', status: 'worker' });
        },
    ).catch((error: unknown) => {
        reply({ type: 'error', status: error instanceof MediaRuntimeError ? error.status : 'worker' });
    });
});
