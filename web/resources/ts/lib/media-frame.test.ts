import { describe, expect, it } from 'vitest';

import { failureOfStatus, MediaFrameError, OPS, parseResponse, REQUEST_HEAD, requestFrame, ROLES, type MediaJob } from './media-frame';

const PROBE: MediaJob = { op: OPS.probe, role: ROLES.none, orientation: 0, cols: 0 };
const STRIP: MediaJob = { op: OPS.strip, role: ROLES.none, orientation: 0, cols: 0 };
const PROTECTED: MediaJob = { op: OPS.transcode, role: ROLES.protectedPaste, orientation: 0, cols: 0 };
const PUBLIC: MediaJob = { op: OPS.transcode, role: ROLES.publicPaste, orientation: 6, cols: 0 };
const ASCII: MediaJob = { op: OPS.ascii, role: ROLES.none, orientation: 0, cols: 40 };

class Writer {
    private readonly bytes: number[] = [0x44, 0x58, 0x4d, 0x52, 0x01];

    u8(value: number): this {
        this.bytes.push(value & 0xff);
        return this;
    }

    u16(value: number): this {
        return this.u8(value >> 8).u8(value);
    }

    u32(value: number): this {
        return this.u16(Math.floor(value / 0x1_0000)).u16(value & 0xffff);
    }

    raw(values: Iterable<number>): this {
        for (const value of values) {
            this.u8(value);
        }
        return this;
    }

    done(): Uint8Array {
        return Uint8Array.from(this.bytes);
    }
}

function variant(writer: Writer, code: number, width: number, height: number, length: number): Writer {
    return writer.u8(code).u16(width).u16(height).u32(length).raw(new Uint8Array(length).fill(code + 1));
}

function transcodeResponse(digest = 0, variants: (writer: Writer) => Writer = (w) => variant(variant(w.u8(2), 0, 320, 240, 3), 1, 1600, 1200, 5)): Uint8Array {
    const writer = new Writer().u8(0).u8(1).u16(4000).u16(3000).raw(new Uint8Array(32).fill(digest)).u32(0).u32(0).u16(0);
    return variants(writer).done();
}

function expectInvalid(frame: Uint8Array, job: MediaJob): void {
    expect(() => parseResponse(frame, job)).toThrow(MediaFrameError);
}

describe('media job frames', () => {
    it('writes the 22-byte head and the input exactly once', () => {
        const frame = requestFrame({ ...PUBLIC, maxInput: 1000, maxPixels: 2000 }, Uint8Array.of(9, 8, 7));
        expect([...frame.slice(0, 4)]).toEqual([0x44, 0x58, 0x4d, 0x4a]);
        expect(frame[4]).toBe(1);
        expect(frame[5]).toBe(OPS.transcode);
        expect(frame[6]).toBe(ROLES.publicPaste);
        expect(frame[7]).toBe(6);
        const view = new DataView(frame.buffer);
        expect(view.getUint32(8)).toBe(1000);
        expect(view.getUint32(12)).toBe(2000);
        expect(view.getUint16(16)).toBe(0);
        expect(view.getUint32(18)).toBe(3);
        expect([...frame.slice(REQUEST_HEAD)]).toEqual([9, 8, 7]);
        expect(frame.length).toBe(REQUEST_HEAD + 3);
    });

    it('refuses requests outside the frame rules', () => {
        const input = Uint8Array.of(1);
        expect(() => requestFrame(PROBE, new Uint8Array(0))).toThrow(MediaFrameError);
        expect(() => requestFrame({ ...PROBE, maxInput: 1 }, Uint8Array.of(1, 2))).toThrow(MediaFrameError);
        expect(() => requestFrame({ ...PROBE, maxInput: 20_971_521 }, input)).toThrow(MediaFrameError);
        expect(() => requestFrame({ ...PROBE, role: ROLES.publicPaste }, input)).toThrow(MediaFrameError);
        expect(() => requestFrame({ ...PROTECTED, role: ROLES.none }, input)).toThrow(MediaFrameError);
        expect(() => requestFrame({ ...PROTECTED, orientation: 3 }, input)).toThrow(MediaFrameError);
        expect(() => requestFrame({ ...PUBLIC, orientation: 9 }, input)).toThrow(MediaFrameError);
        expect(() => requestFrame({ ...ASCII, cols: 39 }, input)).toThrow(MediaFrameError);
        expect(() => requestFrame({ ...ASCII, cols: 161 }, input)).toThrow(MediaFrameError);
        expect(() => requestFrame({ ...PROBE, cols: 40 }, input)).toThrow(MediaFrameError);
        expect(requestFrame(ASCII, input).length).toBe(REQUEST_HEAD + 1);
    });

    it('reads probe, strip, transcode and ascii results', () => {
        const probe = parseResponse(new Writer().u8(0).u8(1).u16(640).u16(480).u16(1).u8(0).u8(1).u32(1234).done(), PROBE);
        expect(probe).toEqual({ ok: true, result: { op: 'probe', format: 1, width: 640, height: 480, frames: 1, alpha: false, orientation: 1, containerLen: 1234 } });
        const strip = parseResponse(new Writer().u8(0).u8(2).u8(6).u32(3).raw([1, 2, 3]).done(), STRIP);
        expect(strip.ok && strip.result.op === 'strip' ? [...strip.result.file] : null).toEqual([1, 2, 3]);
        const transcoded = parseResponse(transcodeResponse(), PROTECTED);
        expect(transcoded.ok && transcoded.result.op === 'transcode' ? transcoded.result.variants.map((item) => [item.variant, item.width, item.bytes.length]) : null).toEqual([
            [0, 320, 3],
            [1, 1600, 5],
        ]);
        const art = Array.from({ length: 2 }, () => '#'.repeat(40)).join('\n');
        const ascii = parseResponse(new Writer().u8(0).u16(40).u16(2).u32(art.length).raw(new TextEncoder().encode(art)).done(), ASCII);
        expect(ascii.ok && ascii.result.op === 'ascii' ? ascii.result.text : null).toBe(art);
    });

    it('maps a refusal status and refuses a result after it', () => {
        expect(parseResponse(new Writer().u8(1).done(), PROBE)).toEqual({ ok: false, status: 'format' });
        expect(parseResponse(new Writer().u8(6).done(), PROTECTED)).toEqual({ ok: false, status: 'output' });
        expectInvalid(new Writer().u8(9).done(), PROBE);
        expectInvalid(new Writer().u8(1).u8(0).done(), PROBE);
        expect(failureOfStatus('output')).toBe('too_large');
        expect(failureOfStatus('memory')).toBe('pixels');
        expect(failureOfStatus('trailing')).toBe('decode');
        expect(failureOfStatus('options')).toBe('worker');
    });

    it('refuses malformed responses', () => {
        expectInvalid(Uint8Array.of(0x44, 0x58, 0x4d, 0x4a, 1, 0), PROBE);
        expectInvalid(Uint8Array.of(0x44, 0x58, 0x4d, 0x52, 2, 0), PROBE);
        expectInvalid(new Writer().u8(0).u8(1).u16(640).u16(480).u16(1).u8(0).u8(1).u32(1234).u8(0).done(), PROBE);
        expectInvalid(new Writer().u8(0).u8(5).u16(640).u16(480).u16(1).u8(0).u8(1).u32(1234).done(), PROBE);
        expectInvalid(new Writer().u8(0).u8(1).u16(0).u16(480).u16(1).u8(0).u8(1).u32(1234).done(), PROBE);
        expectInvalid(new Writer().u8(0).u8(1).u16(10_000).u16(10_000).u16(1).u8(0).u8(1).u32(1234).done(), PROBE);
        expectInvalid(new Writer().u8(0).u8(2).u8(6).u32(4).raw([1, 2, 3]).done(), STRIP);
        expectInvalid(transcodeResponse(7), PROTECTED);
        expect(parseResponse(transcodeResponse(7), { ...PUBLIC, orientation: 0 }).ok).toBe(true);
        expectInvalid(
            transcodeResponse(0, (w) => variant(variant(w.u8(2), 1, 1600, 1200, 5), 0, 320, 240, 3)),
            PROTECTED,
        );
        expectInvalid(
            transcodeResponse(0, (w) => variant(w.u8(1), 0, 320, 240, 3)),
            PROTECTED,
        );
        expectInvalid(
            transcodeResponse(0, (w) => variant(w.u8(1), 1, 1601, 1200, 5)),
            PROTECTED,
        );
        expectInvalid(
            transcodeResponse(0, (w) => w.u8(1).u8(1).u16(1600).u16(1200).u32(262_141)),
            PROTECTED,
        );
        const badLines = `${'#'.repeat(40)}\n${'#'.repeat(39)}`;
        expectInvalid(new Writer().u8(0).u16(40).u16(2).u32(badLines.length).raw(new TextEncoder().encode(badLines)).done(), ASCII);
        const control = `${'#'.repeat(39)}\u0007`;
        expectInvalid(new Writer().u8(0).u16(40).u16(1).u32(control.length).raw(new TextEncoder().encode(control)).done(), ASCII);
        expectInvalid(new Writer().u8(0).u16(41).u16(1).u32(41).raw(new Uint8Array(41).fill(35)).done(), ASCII);
    });
});
