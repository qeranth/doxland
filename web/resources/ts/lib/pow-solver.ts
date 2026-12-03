import { PrefixHasher } from './sha256';

export interface SolveRequest {
    readonly type: 'solve';
    readonly challenge: string;
    readonly bits: number;
}

export type SolverMessage =
    | { readonly type: 'progress'; readonly hashes: number }
    | { readonly type: 'solved'; readonly nonce: string }
    | { readonly type: 'failed' };

export interface SolverEnvironment {
    readonly now: () => number;
    readonly subtle: SubtleCrypto | null;
    readonly post: (message: SolverMessage) => void;
}

export type SolverMethod = 'scalar' | 'webcrypto';

export interface SolveOptions {
    readonly benchmarkMs: number;
    readonly maxHashes: number;
    readonly batchSize: number;
    readonly onMethod?: (method: SolverMethod) => void;
}

export const PROGRESS_INTERVAL_MS = 250;

export const DEFAULT_SOLVE_OPTIONS: SolveOptions = {
    benchmarkMs: 40,
    maxHashes: 2 ** 32,
    batchSize: 256,
};

const CHALLENGE_PATTERN = /^[\x21-\x7e]{1,256}$/;
const MAX_DIGITS = 20;
const ZERO = 0x30;
const NINE = 0x39;

export function parseSolveRequest(data: unknown): SolveRequest | null {
    if (typeof data !== 'object' || data === null) {
        return null;
    }
    const type: unknown = Reflect.get(data, 'type');
    const challenge: unknown = Reflect.get(data, 'challenge');
    const bits: unknown = Reflect.get(data, 'bits');
    if (type !== 'solve' || typeof challenge !== 'string' || typeof bits !== 'number') {
        return null;
    }
    if (!CHALLENGE_PATTERN.test(challenge) || !Number.isInteger(bits) || bits < 1 || bits > 32) {
        return null;
    }
    return { type: 'solve', challenge, bits };
}

export class NonceCounter {
    readonly digits = new Uint8Array(MAX_DIGITS);
    length = 1;

    constructor() {
        this.digits[0] = ZERO;
    }

    increment(): boolean {
        let i = this.length - 1;
        while (i >= 0) {
            const digit = this.digits[i] ?? ZERO;
            if (digit < NINE) {
                this.digits[i] = digit + 1;
                return true;
            }
            this.digits[i] = ZERO;
            i -= 1;
        }
        if (this.length === MAX_DIGITS) {
            return false;
        }
        this.digits[0] = ZERO + 1;
        this.digits[this.length] = ZERO;
        this.length += 1;
        return true;
    }

    toString(): string {
        let out = '';
        for (let i = 0; i < this.length; i += 1) {
            out += String.fromCharCode(this.digits[i] ?? ZERO);
        }
        return out;
    }
}

export function leadingZeroBits(digest: Uint8Array): number {
    let bits = 0;
    for (const byte of digest) {
        if (byte === 0) {
            bits += 8;
            continue;
        }
        return bits + Math.clz32(byte) - 24;
    }
    return bits;
}

class Progress {
    hashes = 0;
    private last: number;

    constructor(private readonly env: SolverEnvironment) {
        this.last = env.now();
    }

    tick(now: number): void {
        if (now - this.last >= PROGRESS_INTERVAL_MS) {
            this.last = now;
            this.env.post({ type: 'progress', hashes: this.hashes });
        }
    }
}

interface Run {
    readonly nonce: string | null;
    readonly hashes: number;
    readonly elapsed: number;
    readonly exhausted: boolean;
}

function runScalar(hasher: PrefixHasher, counter: NonceCounter, bits: number, progress: Progress, env: SolverEnvironment, until: number, budget: number): Run {
    const started = env.now();
    let hashes = 0;
    let reported = 0;
    const flush = (): void => {
        progress.hashes += hashes - reported;
        reported = hashes;
    };
    while (hashes < budget) {
        const word = hasher.firstWord(counter.digits, counter.length);
        hashes += 1;
        if (Math.clz32(word) >= bits) {
            flush();
            return { nonce: counter.toString(), hashes, elapsed: env.now() - started, exhausted: false };
        }
        if (!counter.increment()) {
            break;
        }
        if ((hashes & 1023) === 0) {
            flush();
            const now = env.now();
            progress.tick(now);
            if (now >= until) {
                return { nonce: null, hashes, elapsed: now - started, exhausted: false };
            }
        }
    }
    flush();
    return { nonce: null, hashes, elapsed: env.now() - started, exhausted: true };
}

async function runWebCrypto(
    subtle: SubtleCrypto,
    prefix: Uint8Array,
    counter: NonceCounter,
    bits: number,
    progress: Progress,
    env: SolverEnvironment,
    until: number,
    budget: number,
    batchSize: number,
): Promise<Run> {
    const started = env.now();
    let hashes = 0;
    while (hashes < budget) {
        const size = Math.min(batchSize, budget - hashes);
        const nonces: string[] = [];
        const pending: Promise<ArrayBuffer>[] = [];
        let exhausted = false;
        for (let i = 0; i < size; i += 1) {
            const input = new Uint8Array(prefix.length + counter.length);
            input.set(prefix);
            input.set(counter.digits.subarray(0, counter.length), prefix.length);
            nonces.push(counter.toString());
            pending.push(subtle.digest('SHA-256', input));
            if (!counter.increment()) {
                exhausted = true;
                break;
            }
        }
        const digests = await Promise.all(pending);
        for (let i = 0; i < digests.length; i += 1) {
            const digest = digests[i];
            if (digest !== undefined && leadingZeroBits(new Uint8Array(digest, 0, 4)) >= bits) {
                hashes += i + 1;
                progress.hashes += i + 1;
                return { nonce: nonces[i] ?? null, hashes, elapsed: env.now() - started, exhausted: false };
            }
        }
        hashes += digests.length;
        progress.hashes += digests.length;
        const now = env.now();
        progress.tick(now);
        if (exhausted) {
            return { nonce: null, hashes, elapsed: now - started, exhausted: true };
        }
        if (now >= until) {
            return { nonce: null, hashes, elapsed: now - started, exhausted: false };
        }
    }
    return { nonce: null, hashes, elapsed: env.now() - started, exhausted: true };
}

function rate(run: Run): number {
    return run.hashes / Math.max(run.elapsed, 0.001);
}

export async function solve(request: SolveRequest, env: SolverEnvironment, options: SolveOptions = DEFAULT_SOLVE_OPTIONS): Promise<string | null> {
    const prefix = new TextEncoder().encode(`${request.challenge}:`);
    const hasher = new PrefixHasher(prefix);
    const counter = new NonceCounter();
    const progress = new Progress(env);
    let remaining = options.maxHashes;

    const scalarBench = runScalar(hasher, counter, request.bits, progress, env, env.now() + options.benchmarkMs, remaining);
    remaining -= scalarBench.hashes;
    if (scalarBench.nonce !== null || scalarBench.exhausted || remaining <= 0) {
        return scalarBench.nonce;
    }

    let method: SolverMethod = 'scalar';
    if (env.subtle !== null) {
        const subtle = env.subtle;
        const webBench = await runWebCrypto(subtle, prefix, counter, request.bits, progress, env, env.now() + options.benchmarkMs, remaining, options.batchSize);
        remaining -= webBench.hashes;
        if (webBench.nonce !== null || webBench.exhausted || remaining <= 0) {
            return webBench.nonce;
        }
        if (rate(webBench) > rate(scalarBench)) {
            method = 'webcrypto';
        }
    }
    options.onMethod?.(method);

    if (method === 'webcrypto' && env.subtle !== null) {
        const run = await runWebCrypto(env.subtle, prefix, counter, request.bits, progress, env, Number.POSITIVE_INFINITY, remaining, options.batchSize);
        return run.nonce;
    }
    const run = runScalar(hasher, counter, request.bits, progress, env, Number.POSITIVE_INFINITY, remaining);
    return run.nonce;
}
