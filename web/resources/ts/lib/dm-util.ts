import { decodeBase64Url } from './base64url';

export const DAY_MS = 86_400_000;
export const ZERO_DEVICE = new Uint8Array(16);
export const UUID_TEXT = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;

export class DmFailure extends Error {
    constructor(readonly code: string) {
        super(code);
        this.name = 'DmFailure';
    }
}

export interface Freeable {
    free(): void;
}

export function release(...items: (Freeable | null | undefined)[]): void {
    for (const item of items) {
        item?.free();
    }
}

export function own(view: Uint8Array): Uint8Array<ArrayBuffer> {
    return Uint8Array.from(view);
}

export function uuidBytes(text: string): Uint8Array<ArrayBuffer> {
    const hex = text.replaceAll('-', '');
    if (!/^[0-9a-f]{32}$/.test(hex)) {
        throw new DmFailure('dm_header');
    }
    return Uint8Array.from({ length: 16 }, (_, index) => Number.parseInt(hex.slice(index * 2, index * 2 + 2), 16));
}

export function uuidText(bytes: Uint8Array): string {
    const hex = Array.from(bytes, (byte) => byte.toString(16).padStart(2, '0')).join('');
    return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`;
}

export function unhex(text: string): Uint8Array<ArrayBuffer> {
    if (!/^(?:[0-9a-f]{2})+$/.test(text)) {
        throw new DmFailure('dm_header');
    }
    return Uint8Array.from({ length: text.length / 2 }, (_, index) => Number.parseInt(text.slice(index * 2, index * 2 + 2), 16));
}

export function hex(bytes: Uint8Array): string {
    return Array.from(bytes, (byte) => byte.toString(16).padStart(2, '0')).join('');
}

export function same(a: Uint8Array, b: Uint8Array): boolean {
    if (a.length !== b.length) {
        return false;
    }
    let diff = 0;
    for (let index = 0; index < a.length; index += 1) {
        diff |= (a[index] ?? 0) ^ (b[index] ?? 0);
    }
    return diff === 0;
}

export function bytesField(body: unknown, name: string, min = 1, max = 1_048_576): Uint8Array<ArrayBuffer> {
    const value: unknown = typeof body === 'object' && body !== null ? Reflect.get(body, name) : undefined;
    const decoded = typeof value === 'string' ? decodeBase64Url(value) : null;
    if (decoded === null || decoded.length < min || decoded.length > max) {
        throw new DmFailure('dm_header');
    }
    return decoded;
}

export function intField(body: unknown, name: string, max = Number.MAX_SAFE_INTEGER): number {
    const value: unknown = typeof body === 'object' && body !== null ? Reflect.get(body, name) : undefined;
    if (typeof value !== 'number' || !Number.isSafeInteger(value) || value < 0 || value > max) {
        throw new DmFailure('dm_header');
    }
    return value;
}

export function stringField(body: unknown, name: string, pattern: RegExp): string {
    const value: unknown = typeof body === 'object' && body !== null ? Reflect.get(body, name) : undefined;
    if (typeof value !== 'string' || !pattern.test(value)) {
        throw new DmFailure('dm_header');
    }
    return value;
}

export function errorCode(body: unknown): string {
    const error: unknown = typeof body === 'object' && body !== null ? Reflect.get(body, 'error') : null;
    const code: unknown = typeof error === 'object' && error !== null ? Reflect.get(error, 'code') : null;
    return typeof code === 'string' && /^[a-z_]{1,40}$/.test(code) ? code : 'failed';
}

export function day(now: number): number {
    return Math.floor(now / DAY_MS);
}

export function wasm<T>(run: () => T, code: string): T {
    try {
        return run();
    } catch (error) {
        throw error instanceof DmFailure ? error : new DmFailure(error instanceof Error && /^(?:dm|crew|group)_[a-z_]+$|^decrypt$/.test(error.message) ? error.message : code);
    }
}
