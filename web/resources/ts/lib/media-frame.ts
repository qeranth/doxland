export const MEDIA_MAX_INPUT = 20_971_520;
export const MEDIA_MAX_PIXELS = 50_000_000;
export const MEDIA_MAX_DIM = 16_384;
export const MEDIA_MAX_ASCII_ROWS = 400;
export const ASCII_MIN_COLS = 40;
export const ASCII_MAX_COLS = 160;
export const REQUEST_HEAD = 22;
export const RESPONSE_HEAD = 6;

const REQUEST_MAGIC = [0x44, 0x58, 0x4d, 0x4a] as const;
const RESPONSE_MAGIC = [0x44, 0x58, 0x4d, 0x52] as const;
const VERSION = 0x01;

export const OPS = { probe: 1, strip: 2, transcode: 3, ascii: 4 } as const;
export const ROLES = { none: 0, protectedPaste: 1, publicPaste: 2, message: 3 } as const;
export const VARIANT_CODES = { thumb: 0, display: 1, full: 2, medium: 3 } as const;
export const VARIANT_EDGE: Readonly<Record<VariantCode, number>> = { 0: 320, 1: 1600, 2: 4096, 3: 800 };
export const VARIANT_CAP: Readonly<Record<VariantCode, number>> = { 0: 262_140, 1: 4_194_300, 2: 12_582_908, 3: 1_048_572 };
export const FORMATS = { 1: 'jpeg', 2: 'png', 3: 'webp', 4: 'gif' } as const;
export const CONTENT_TYPES = { 1: 'image/jpeg', 2: 'image/webp' } as const;
export const MEDIA_STATUS = ['ok', 'format', 'too_large', 'pixels', 'decode', 'trailing', 'output', 'memory', 'options'] as const;

export type Op = (typeof OPS)[keyof typeof OPS];
export type Role = (typeof ROLES)[keyof typeof ROLES];
export type VariantCode = (typeof VARIANT_CODES)[keyof typeof VARIANT_CODES];
export type FormatCode = keyof typeof FORMATS;
export type ContentTypeCode = keyof typeof CONTENT_TYPES;
export type MediaStatus = Exclude<(typeof MEDIA_STATUS)[number], 'ok'>;
export type PhotoFailure = 'format' | 'too_large' | 'pixels' | 'decode' | 'worker' | 'timeout';

export interface Probe {
    readonly op: 'probe';
    readonly format: FormatCode;
    readonly width: number;
    readonly height: number;
    readonly frames: number;
    readonly alpha: boolean;
    readonly orientation: number;
    readonly containerLen: number;
}

export interface Stripped {
    readonly op: 'strip';
    readonly format: FormatCode;
    readonly orientation: number;
    readonly file: Uint8Array<ArrayBuffer>;
}

export interface Variant {
    readonly variant: VariantCode;
    readonly width: number;
    readonly height: number;
    readonly bytes: Uint8Array<ArrayBuffer>;
}

export interface Transcoded {
    readonly op: 'transcode';
    readonly contentType: ContentTypeCode;
    readonly width: number;
    readonly height: number;
    readonly pixelDigest: Uint8Array<ArrayBuffer>;
    readonly phash: bigint;
    readonly docScore: number;
    readonly variants: readonly Variant[];
}

export interface Ascii {
    readonly op: 'ascii';
    readonly cols: number;
    readonly rows: number;
    readonly text: string;
}

export type MediaResult = Probe | Stripped | Transcoded | Ascii;
export type MediaOutcome = { readonly ok: true; readonly result: MediaResult } | { readonly ok: false; readonly status: MediaStatus };

export interface MediaJob {
    readonly op: Op;
    readonly role: Role;
    readonly orientation: number;
    readonly cols: number;
    readonly maxInput?: number;
    readonly maxPixels?: number;
}

export class MediaFrameError extends Error {
    constructor(readonly reason: string) {
        super(reason);
        this.name = 'MediaFrameError';
    }
}

function invalid(reason: string): never {
    throw new MediaFrameError(reason);
}

function isRole(op: Op, role: Role): boolean {
    return op === OPS.transcode ? role !== ROLES.none : role === ROLES.none;
}

export function requestFrame(job: MediaJob, input: Uint8Array): Uint8Array<ArrayBuffer> {
    const maxInput = job.maxInput ?? MEDIA_MAX_INPUT;
    const maxPixels = job.maxPixels ?? MEDIA_MAX_PIXELS;
    if (!Number.isInteger(maxInput) || maxInput < 1 || maxInput > MEDIA_MAX_INPUT || !Number.isInteger(maxPixels) || maxPixels < 1 || maxPixels > MEDIA_MAX_PIXELS) {
        invalid('caps');
    }
    if (input.length === 0 || input.length > maxInput) {
        invalid('input');
    }
    if (!isRole(job.op, job.role)) {
        invalid('role');
    }
    const oriented = job.orientation !== 0;
    if (!Number.isInteger(job.orientation) || job.orientation < 0 || job.orientation > 8 || (oriented && (job.op !== OPS.transcode || job.role !== ROLES.publicPaste))) {
        invalid('orientation');
    }
    const asciiCols = job.op === OPS.ascii;
    if (!Number.isInteger(job.cols) || (asciiCols ? job.cols < ASCII_MIN_COLS || job.cols > ASCII_MAX_COLS : job.cols !== 0)) {
        invalid('cols');
    }
    const frame = new Uint8Array(REQUEST_HEAD + input.length);
    const view = new DataView(frame.buffer);
    frame.set(REQUEST_MAGIC, 0);
    frame[4] = VERSION;
    frame[5] = job.op;
    frame[6] = job.role;
    frame[7] = job.orientation;
    view.setUint32(8, maxInput);
    view.setUint32(12, maxPixels);
    view.setUint16(16, job.cols);
    view.setUint32(18, input.length);
    frame.set(input, REQUEST_HEAD);
    return frame;
}

class Reader {
    private offset: number;
    private readonly view: DataView;

    constructor(
        private readonly bytes: Uint8Array,
        start: number,
    ) {
        this.offset = start;
        this.view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    }

    remaining(): number {
        return this.bytes.length - this.offset;
    }

    need(length: number): void {
        if (length < 0 || this.remaining() < length) {
            invalid('length');
        }
    }

    u8(): number {
        this.need(1);
        const value = this.view.getUint8(this.offset);
        this.offset += 1;
        return value;
    }

    u16(): number {
        this.need(2);
        const value = this.view.getUint16(this.offset);
        this.offset += 2;
        return value;
    }

    u32(): number {
        this.need(4);
        const value = this.view.getUint32(this.offset);
        this.offset += 4;
        return value;
    }

    u64(): bigint {
        this.need(8);
        const value = this.view.getBigUint64(this.offset);
        this.offset += 8;
        return value;
    }

    take(length: number): Uint8Array<ArrayBuffer> {
        this.need(length);
        const out = this.bytes.slice(this.offset, this.offset + length);
        this.offset += length;
        return out;
    }

    end(): void {
        if (this.remaining() !== 0) {
            invalid('trailing');
        }
    }
}

function format(value: number): FormatCode {
    return value === 1 || value === 2 || value === 3 || value === 4 ? value : invalid('format');
}

function orientation(value: number): number {
    return value >= 1 && value <= 8 ? value : invalid('orientation');
}

function dimension(value: number, max: number): number {
    return value >= 1 && value <= max ? value : invalid('dimension');
}

function isVariantCode(value: number): value is VariantCode {
    return value === 0 || value === 1 || value === 2 || value === 3;
}

function readProbe(reader: Reader): Probe {
    const fmt = format(reader.u8());
    const width = dimension(reader.u16(), MEDIA_MAX_DIM);
    const height = dimension(reader.u16(), MEDIA_MAX_DIM);
    const frames = reader.u16();
    const alpha = reader.u8();
    const turned = orientation(reader.u8());
    const containerLen = reader.u32();
    if (frames < 1 || alpha > 1 || width * height > MEDIA_MAX_PIXELS || containerLen < 1 || containerLen > MEDIA_MAX_INPUT) {
        invalid('probe');
    }
    return { op: 'probe', format: fmt, width, height, frames, alpha: alpha === 1, orientation: turned, containerLen };
}

function readStrip(reader: Reader): Stripped {
    const fmt = format(reader.u8());
    const turned = orientation(reader.u8());
    const length = reader.u32();
    if (length < 1 || length > MEDIA_MAX_INPUT) {
        invalid('length');
    }
    return { op: 'strip', format: fmt, orientation: turned, file: reader.take(length) };
}

function zero(bytes: Uint8Array): boolean {
    return bytes.every((byte) => byte === 0);
}

function readTranscode(reader: Reader, role: Role): Transcoded {
    const contentType = reader.u8();
    if (contentType !== 1 && contentType !== 2) {
        invalid('content_type');
    }
    const width = dimension(reader.u16(), MEDIA_MAX_DIM);
    const height = dimension(reader.u16(), MEDIA_MAX_DIM);
    if (width * height > MEDIA_MAX_PIXELS) {
        invalid('pixels');
    }
    const pixelDigest = reader.take(32);
    const phash = reader.u64();
    const docScore = reader.u16();
    const hidden = role === ROLES.protectedPaste || role === ROLES.message;
    if ((hidden && (!zero(pixelDigest) || phash !== 0n || docScore !== 0)) || docScore > 1000) {
        invalid('analysis');
    }
    const count = reader.u8();
    if (count < 1 || count > 4) {
        invalid('count');
    }
    const longest = Math.max(width, height);
    const variants: Variant[] = [];
    let previous = -1;
    for (let index = 0; index < count; index += 1) {
        const code = reader.u8();
        if (!isVariantCode(code) || code <= previous) {
            invalid('variant');
        }
        previous = code;
        const edge = VARIANT_EDGE[code];
        const vw = dimension(reader.u16(), edge);
        const vh = dimension(reader.u16(), edge);
        const length = reader.u32();
        if (Math.max(vw, vh) > longest || length < 1 || length > VARIANT_CAP[code]) {
            invalid('variant_size');
        }
        variants.push({ variant: code, width: vw, height: vh, bytes: reader.take(length) });
    }
    if (!variants.some((item) => item.variant === VARIANT_CODES.display)) {
        invalid('display');
    }
    return { op: 'transcode', contentType, width, height, pixelDigest, phash, docScore, variants };
}

const CONTROL = /[\u0000-\u0009\u000b-\u001f\u007f-\u009f\u200e\u200f\u202a-\u202e\u2066-\u2069]/u;

function readAscii(reader: Reader, cols: number): Ascii {
    const width = reader.u16();
    const rows = reader.u16();
    const length = reader.u32();
    if (width !== cols || rows < 1 || rows > MEDIA_MAX_ASCII_ROWS || length < 1 || length > rows * (cols * 4 + 1)) {
        invalid('ascii');
    }
    let text: string;
    try {
        text = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true }).decode(reader.take(length));
    } catch {
        invalid('utf8');
    }
    const lines = text.split('\n');
    if (lines.length !== rows || lines.some((line) => [...line].length !== cols || CONTROL.test(line))) {
        invalid('ascii_lines');
    }
    return { op: 'ascii', cols, rows, text };
}

export function parseResponse(frame: Uint8Array, job: MediaJob): MediaOutcome {
    if (frame.length < RESPONSE_HEAD || RESPONSE_MAGIC.some((byte, index) => frame[index] !== byte) || frame[4] !== VERSION) {
        invalid('head');
    }
    const status = frame[5] ?? 255;
    if (status >= MEDIA_STATUS.length) {
        invalid('status');
    }
    const reader = new Reader(frame, RESPONSE_HEAD);
    if (status !== 0) {
        reader.end();
        return { ok: false, status: MEDIA_STATUS[status] as MediaStatus };
    }
    let result: MediaResult;
    switch (job.op) {
        case OPS.probe:
            result = readProbe(reader);
            break;
        case OPS.strip:
            result = readStrip(reader);
            break;
        case OPS.transcode:
            result = readTranscode(reader, job.role);
            break;
        default:
            result = readAscii(reader, job.cols);
    }
    reader.end();
    return { ok: true, result };
}

export function failureOfStatus(status: MediaStatus): PhotoFailure {
    switch (status) {
        case 'format':
            return 'format';
        case 'too_large':
        case 'output':
            return 'too_large';
        case 'pixels':
        case 'memory':
            return 'pixels';
        case 'decode':
        case 'trailing':
            return 'decode';
        default:
            return 'worker';
    }
}

export function contentTypeOf(code: ContentTypeCode): 'image/jpeg' | 'image/webp' {
    return CONTENT_TYPES[code];
}

export function extensionOf(code: ContentTypeCode): 'jpg' | 'webp' {
    return code === 1 ? 'jpg' : 'webp';
}
