import { runVerify } from '../lib/verify';
import { definePage } from '../nav/registry';

definePage('verify', (ctx) => {
    const subtle = globalThis.isSecureContext && typeof crypto === 'object' && typeof crypto.subtle === 'object' ? crypto.subtle : null;
    void runVerify(document, subtle, (input, init) => fetch(input, { ...init, signal: AbortSignal.any([ctx.signal, ...(init.signal === undefined || init.signal === null ? [] : [init.signal])]) }));
    return { destroy: () => undefined };
});
