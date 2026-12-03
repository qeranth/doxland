import { readFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { initSync } from '../../wasm/e2e/doxland_e2e.js';

export interface PasteInputVector {
    readonly title: string;
    readonly syntax: string;
    readonly expires_at: number;
    readonly burn_after_read: boolean;
}

export interface PasteVector {
    readonly name: string;
    readonly mode: 'key' | 'key_passphrase' | 'passphrase';
    readonly master_key: string | null;
    readonly passphrase: string | null;
    readonly argon2id: { readonly m_kib: number; readonly t: number; readonly p: number } | null;
    readonly paste_salt_hex: string;
    readonly envelope_salt_hex: string;
    readonly nonce_prefix_hex: string;
    readonly previous: string | null;
    readonly revision: number;
    readonly parent_hex: string;
    readonly fragment: string;
    readonly content?: string;
    readonly content_pattern?: { readonly repeat: string; readonly bytes: number };
    readonly input: PasteInputVector;
    readonly expected: { readonly title: string; readonly syntax: string; readonly expires_at: number; readonly burn_after_read: boolean; readonly content_len: number; readonly content_sha256_hex: string };
    readonly intermediate: { readonly header_hex: string; readonly commitment_hex: string; readonly context_hex: string; readonly body_len: number; readonly chunk_count: number };
    readonly envelope_id_hex: string;
    readonly envelope_len: number;
    readonly armored?: string;
    readonly armored_in?: string;
}

export interface CommentVector {
    readonly name: string;
    readonly paste: string;
    readonly revision: string;
    readonly armored: string;
    readonly input: string;
    readonly expected: string;
    readonly nonce_hex: string;
    readonly comment_id_hex: string;
    readonly paste_envelope_id_hex: string;
    readonly header_hex: string;
    readonly body_len: number;
}

export interface HistoryVector {
    readonly name: string;
    readonly paste: string;
    readonly envelopes: readonly (string | null)[];
    readonly attested?: readonly (string | null)[];
}

export interface ReviewVector {
    readonly name: string;
    readonly paste: string;
    readonly token: string;
    readonly comment?: string;
    readonly expected?: string;
    readonly expected_content_sha256_hex?: string;
    readonly now?: number;
}

export type Op =
    | { readonly op: 'flip'; readonly at: number; readonly bit: number }
    | { readonly op: 'splice'; readonly at: number; readonly delete: number; readonly insert_hex: string }
    | { readonly op: 'swap'; readonly a: number; readonly b: number; readonly len: number }
    | { readonly op: 'zeros'; readonly at: number; readonly len: number };

export interface NegativeVector {
    readonly name: string;
    readonly operation: 'open' | 'validate' | 'comment' | 'history' | 'review' | 'review_comment';
    readonly expect: { readonly error: string; readonly public: string };
    readonly base?: string;
    readonly base_comment?: string;
    readonly ops?: readonly Op[];
    readonly text?: string;
    readonly armored?: string;
    readonly fragment?: string;
    readonly passphrase?: string | null;
    readonly now?: number;
    readonly paste?: string;
    readonly envelopes?: readonly (string | null)[];
    readonly envelope?: string;
    readonly comment?: string;
    readonly token?: string;
}

export interface Vectors {
    readonly now: number;
    readonly constants: Readonly<Record<string, unknown>> & {
        readonly site_content_max_bytes: number;
        readonly site_armor_max_chars: number;
        readonly comment_armor_min_chars: number;
        readonly comment_armor_max_chars: number;
        readonly argon2id: { readonly key_passphrase_default: readonly [number, number]; readonly passphrase_only_default: readonly [number, number]; readonly passphrase_only_min_chars: number };
    };
    readonly sizes: { readonly body_len_from_content_len: readonly (readonly [number, number])[]; readonly comment_body_len_from_text_len: readonly (readonly [number, number])[]; readonly padme: readonly (readonly [number, number])[] };
    readonly links: { readonly valid: readonly { readonly fragment: string; readonly secret: string | null; readonly pin: string | null }[]; readonly invalid: readonly string[] };
    readonly pastes: readonly PasteVector[];
    readonly comments: readonly CommentVector[];
    readonly histories: readonly HistoryVector[];
    readonly reviews: readonly ReviewVector[];
    readonly v1: readonly { readonly name: string; readonly text: string; readonly fragment: string; readonly passphrase: string | null; readonly expected: string }[];
    readonly negative: readonly NegativeVector[];
}

export interface LargeVectors {
    readonly armored: Readonly<Record<string, string>>;
}

const HERE = dirname(fileURLToPath(import.meta.url));

function load(name: string): unknown {
    return JSON.parse(readFileSync(resolve(HERE, '../../../../docs/vectors', name), 'utf8'));
}

export function loadVectors(): { readonly main: Vectors; readonly large: LargeVectors } {
    const main: Vectors = load('e2e-v2.json') as Vectors;
    const large: LargeVectors = load('e2e-v2-large.json') as LargeVectors;
    return { main, large };
}

export function loadE2eWasm(): void {
    initSync({ module: readFileSync(resolve(HERE, '../../wasm/e2e/doxland_e2e_bg.wasm')) });
}

export function fromHex(text: string): Uint8Array<ArrayBuffer> {
    const out = new Uint8Array(text.length / 2);
    for (let i = 0; i < out.length; i += 1) {
        out[i] = Number.parseInt(text.slice(i * 2, i * 2 + 2), 16);
    }
    return out;
}

export function toHex(bytes: Uint8Array): string {
    return Array.from(bytes, (byte) => byte.toString(16).padStart(2, '0')).join('');
}

export function contentOf(item: PasteVector): string {
    if (item.content !== undefined) {
        return item.content;
    }
    const pattern = item.content_pattern;
    if (pattern === undefined) {
        throw new Error(`${item.name} has no content`);
    }
    return pattern.repeat.repeat(Math.floor(pattern.bytes / pattern.repeat.length) + 1).slice(0, pattern.bytes);
}

export function applyOps(bytes: Uint8Array, ops: readonly Op[]): Uint8Array<ArrayBuffer> {
    let out = Array.from(bytes);
    for (const op of ops) {
        switch (op.op) {
            case 'flip':
                out[op.at] = (out[op.at] ?? 0) ^ (1 << op.bit);
                break;
            case 'splice':
                out.splice(op.at, op.delete, ...fromHex(op.insert_hex));
                break;
            case 'swap': {
                const left = out.slice(op.a, op.a + op.len);
                const right = out.slice(op.b, op.b + op.len);
                out.splice(op.b, op.len, ...left);
                out.splice(op.a, op.len, ...right);
                break;
            }
            case 'zeros':
                out = [...out.slice(0, op.at), ...new Array<number>(op.len).fill(0), ...out.slice(op.at)];
                break;
        }
    }
    return Uint8Array.from(out);
}

export function queue(values: readonly Uint8Array<ArrayBuffer>[]): (length: number) => Uint8Array<ArrayBuffer> {
    const pending = [...values];
    return (length) => {
        const next = pending.shift();
        if (next === undefined || next.length !== length) {
            throw new Error(`unexpected random draw of ${length} bytes`);
        }
        return Uint8Array.from(next);
    };
}

export async function sha256Hex(text: string): Promise<string> {
    return toHex(new Uint8Array(await crypto.subtle.digest('SHA-256', new TextEncoder().encode(text))));
}
