import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { framePhase, measure, mutate } from './frame';

let frames: FrameRequestCallback[] = [];

function runFrame(): void {
    const due = frames;
    frames = [];
    for (const callback of due) {
        callback(0);
    }
}

beforeEach(() => {
    frames = [];
    vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) => {
        frames.push(callback);
        return frames.length;
    });
});

afterEach(() => {
    while (frames.length > 0) {
        runFrame();
    }
});

describe('the frame scheduler', () => {
    it('runs every read of a frame before its writes, and a read asked for during writes in the next frame', async () => {
        const log: string[] = [];
        void mutate(() => {
            log.push('write-1');
            void measure(() => log.push(`late-read:${framePhase()}`));
        });
        void measure(() => log.push(`read-1:${framePhase()}`));
        void measure(() => {
            log.push('read-2');
            void mutate(() => log.push('write-from-read'));
        });
        runFrame();
        expect(log).toEqual(['read-1:read', 'read-2', 'write-1', 'write-from-read']);
        runFrame();
        expect(log).toEqual(['read-1:read', 'read-2', 'write-1', 'write-from-read', 'late-read:read']);
        await Promise.resolve();
    });

    it('keeps going after a failing task and resolves the values', async () => {
        const failing = measure(() => {
            throw new Error('boom');
        });
        const value = measure(() => 42);
        runFrame();
        await expect(failing).rejects.toThrow('boom');
        await expect(value).resolves.toBe(42);
    });
});
