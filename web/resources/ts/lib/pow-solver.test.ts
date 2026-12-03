import { describe, expect, it } from 'vitest';

import vectors from '../../../../docs/vectors/pow.json';
import { leadingZeroBits, NonceCounter, parseSolveRequest, PROGRESS_INTERVAL_MS, solve, type SolverEnvironment, type SolverMessage, type SolverMethod } from './pow-solver';
import { PrefixHasher } from './sha256';

function fromHex(text: string): Uint8Array {
    const out = new Uint8Array(text.length / 2);
    for (let i = 0; i < out.length; i += 1) {
        out[i] = Number.parseInt(text.slice(i * 2, i * 2 + 2), 16);
    }
    return out;
}

function hex(bytes: Uint8Array): string {
    return Array.from(bytes, (b) => b.toString(16).padStart(2, '0')).join('');
}

function digestOf(challenge: string, nonce: string): Uint8Array {
    const hasher = new PrefixHasher(new TextEncoder().encode(`${challenge}:`));
    const suffix = new TextEncoder().encode(nonce);
    return hasher.digest(suffix, suffix.length);
}

function environment(subtle: SubtleCrypto | null, messages: SolverMessage[], tick = 0): SolverEnvironment {
    let clock = 0;
    return {
        now: () => {
            clock += tick;
            return tick === 0 ? performance.now() : clock;
        },
        subtle,
        post: (message) => {
            messages.push(message);
        },
    };
}

describe('NonceCounter', () => {
    it('counts in canonical decimal without leading zeros', () => {
        const counter = new NonceCounter();
        for (let n = 0; n <= 120_000; n += 1) {
            expect(counter.toString()).toBe(String(n));
            expect(counter.increment()).toBe(true);
        }
    });

    it('stops at twenty digits', () => {
        const counter = new NonceCounter();
        counter.digits.fill(0x39);
        counter.length = 20;
        expect(counter.increment()).toBe(false);
    });
});

describe('leadingZeroBits', () => {
    it('counts bits across bytes', () => {
        expect(leadingZeroBits(new Uint8Array([0x80]))).toBe(0);
        expect(leadingZeroBits(new Uint8Array([0x01]))).toBe(7);
        expect(leadingZeroBits(new Uint8Array([0x00, 0x00, 0x0f]))).toBe(20);
        expect(leadingZeroBits(new Uint8Array([0, 0]))).toBe(16);
    });
});

describe('PoW vectors', () => {
    it('reproduce the solution digests', () => {
        for (const vector of vectors.valid) {
            const digest = digestOf(vector.challenge, vector.solution_nonce);
            expect(hex(digest)).toBe(vector.solution_digest_hex);
            expect(leadingZeroBits(digest)).toBe(vector.solution_leading_zero_bits);
            expect(leadingZeroBits(digest)).toBeGreaterThanOrEqual(vector.bits);
        }
        const insufficient = vectors.invalid.find((item) => item.reason === 'insufficient_work');
        expect(insufficient).toBeDefined();
        if (insufficient !== undefined && 'digest_hex' in insufficient) {
            const digest = digestOf(insufficient.challenge, insufficient.nonce);
            expect(hex(digest)).toBe(insufficient.digest_hex);
            expect(leadingZeroBits(digest)).toBe(insufficient.leading_zero_bits);
        }
    });

    it('are solved to the first valid nonce with the scalar solver', async () => {
        for (const vector of vectors.valid) {
            const nonce = await solve({ type: 'solve', challenge: vector.challenge, bits: vector.bits }, environment(null, []));
            expect(nonce).toBe(vector.solution_nonce);
            expect(fromHex(vector.solution_digest_hex).length).toBe(32);
        }
    });

    it('are solved to the first valid nonce when WebCrypto batching wins the benchmark', async () => {
        const vector = vectors.valid[0];
        expect(vector).toBeDefined();
        if (vector === undefined) {
            return;
        }
        const methods: SolverMethod[] = [];
        const nonce = await solve({ type: 'solve', challenge: vector.challenge, bits: vector.bits }, environment(crypto.subtle, [], 10), {
            benchmarkMs: 0,
            maxHashes: 2 ** 32,
            batchSize: 4096,
            onMethod: (method) => methods.push(method),
        });
        expect(methods).toEqual(['webcrypto']);
        expect(nonce).toBe(vector.solution_nonce);
    });
});

describe('solve', () => {
    it('picks the faster method from the benchmark', async () => {
        const slow: SubtleCrypto = Object.create(crypto.subtle, {
            digest: {
                value: async (algorithm: AlgorithmIdentifier, data: BufferSource): Promise<ArrayBuffer> => {
                    await new Promise((resolve) => setTimeout(resolve, 5));
                    return crypto.subtle.digest(algorithm, data);
                },
            },
        });
        const methods: SolverMethod[] = [];
        const vector = vectors.valid[1];
        if (vector === undefined) {
            throw new Error('missing vector');
        }
        const nonce = await solve({ type: 'solve', challenge: vector.challenge, bits: vector.bits }, environment(slow, []), {
            benchmarkMs: 20,
            maxHashes: 2 ** 32,
            batchSize: 8,
            onMethod: (method) => methods.push(method),
        });
        expect(methods).toEqual(['scalar']);
        expect(nonce).toBe(vector.solution_nonce);
    });

    it('posts progress at most every 250 ms with growing counts', async () => {
        const messages: SolverMessage[] = [];
        const vector = vectors.valid[1];
        if (vector === undefined) {
            throw new Error('missing vector');
        }
        await solve({ type: 'solve', challenge: vector.challenge, bits: vector.bits }, environment(null, messages, 1));
        const progress = messages.filter((m) => m.type === 'progress');
        expect(progress.length).toBeGreaterThan(0);
        let last = 0;
        for (const message of progress) {
            if (message.type === 'progress') {
                expect(message.hashes).toBeGreaterThan(last);
                last = message.hashes;
            }
        }
        expect(last).toBeLessThanOrEqual(Number(vector.solution_nonce) + 1);
        expect(PROGRESS_INTERVAL_MS).toBe(250);
    });

    it('gives up when the hash budget is spent', async () => {
        const nonce = await solve({ type: 'solve', challenge: 'v1.paste.24.1793427200.AQIDBAUGBwgJCgsMDQ4PEA.AeTdVUo_iq8gQ4DiAv_ghedU2aKGnatackXikZSs_Mg', bits: 32 }, environment(null, []), {
            benchmarkMs: 1,
            maxHashes: 5000,
            batchSize: 16,
        });
        expect(nonce).toBeNull();
    });
});

describe('parseSolveRequest', () => {
    it('accepts the SPEC message', () => {
        expect(parseSolveRequest({ type: 'solve', challenge: 'v1.x', bits: 18 })).toEqual({ type: 'solve', challenge: 'v1.x', bits: 18 });
    });

    it('rejects anything else', () => {
        const bad: unknown[] = [
            null,
            'solve',
            [],
            { type: 'stop' },
            { type: 'solve', challenge: 5, bits: 18 },
            { type: 'solve', challenge: 'v1', bits: '18' },
            { type: 'solve', challenge: 'v1', bits: 18.5 },
            { type: 'solve', challenge: 'v1', bits: 0 },
            { type: 'solve', challenge: 'v1', bits: 33 },
            { type: 'solve', challenge: '', bits: 18 },
            { type: 'solve', challenge: 'a b', bits: 18 },
            { type: 'solve', challenge: 'x'.repeat(257), bits: 18 },
            { type: 'solve', challenge: 'ş', bits: 18 },
        ];
        for (const data of bad) {
            expect(parseSolveRequest(data)).toBeNull();
        }
    });
});
