import { parseSolveRequest, solve, type SolverMessage } from '../lib/pow-solver';

let started = false;

function send(message: SolverMessage): void {
    postMessage(message);
}

addEventListener('message', (event: MessageEvent<unknown>) => {
    const request = parseSolveRequest(event.data);
    if (request === null || started) {
        send({ type: 'failed' });
        return;
    }
    started = true;
    const subtle = globalThis.isSecureContext === true && typeof crypto.subtle === 'object' ? crypto.subtle : null;
    solve(request, { now: () => performance.now(), subtle, post: send }).then(
        (nonce) => {
            send(nonce === null ? { type: 'failed' } : { type: 'solved', nonce });
        },
        () => {
            send({ type: 'failed' });
        },
    );
});
