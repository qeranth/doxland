export type SegmentClass = 't' | 'd' | 'a';
export type LineKind = 'eq' | 'del' | 'ins';

export interface DiffLine {
    readonly kind: LineKind;
    readonly old: number | null;
    readonly new: number | null;
    readonly segments: readonly (readonly [SegmentClass, string])[];
    readonly cut: boolean;
}

export interface DiffHunk {
    readonly oldStart: number;
    readonly oldCount: number;
    readonly newStart: number;
    readonly newCount: number;
    readonly lines: readonly DiffLine[];
}

export interface Diff {
    readonly from: number;
    readonly to: number;
    readonly mode: 'lines' | 'coarse';
    readonly identical: boolean;
    readonly added: number;
    readonly removed: number;
    readonly unchanged: number;
    readonly hunks: readonly DiffHunk[];
    readonly truncated: boolean;
}

export interface DiffRequest {
    readonly type: 'diff';
    readonly old: string;
    readonly new: string;
    readonly from: number;
    readonly to: number;
}

export const MAX_DIFF_LINES = 5000;
export const MAX_LINE_CHARS = 2000;
export const MAX_SEGMENTS = 64;
export const MAX_DIFF_JSON_CHARS = 16_777_216;
const MAX_TEXT_CHARS = 2_097_152;
const MAX_LINE_NUMBER = 10_000_000;

function record(value: unknown): Readonly<Record<string, unknown>> | null {
    return typeof value === 'object' && value !== null && !Array.isArray(value) ? (value as Readonly<Record<string, unknown>>) : null;
}

function exact(value: Readonly<Record<string, unknown>>, keys: readonly string[]): boolean {
    const own = Object.keys(value);
    return own.length === keys.length && keys.every((key) => Object.hasOwn(value, key));
}

function count(value: unknown, max: number): value is number {
    return typeof value === 'number' && Number.isSafeInteger(value) && value >= 0 && value <= max;
}

function revisionNumber(value: unknown): value is number {
    return count(value, 100) && value >= 1;
}

function lineNumber(value: unknown): value is number | null {
    return value === null || (count(value, MAX_LINE_NUMBER) && value >= 1);
}

function segment(value: unknown): readonly [SegmentClass, string] | null {
    if (!Array.isArray(value) || value.length !== 2) {
        return null;
    }
    const [cls, text]: unknown[] = value;
    if ((cls !== 't' && cls !== 'd' && cls !== 'a') || typeof text !== 'string' || text.length > MAX_LINE_CHARS || text.includes('\n')) {
        return null;
    }
    return [cls, text];
}

function line(value: unknown): DiffLine | null {
    if (!Array.isArray(value) || value.length !== 5) {
        return null;
    }
    const [kind, old, next, segments, cut]: unknown[] = value;
    if ((kind !== 'eq' && kind !== 'del' && kind !== 'ins') || !lineNumber(old) || !lineNumber(next) || typeof cut !== 'boolean' || !Array.isArray(segments) || segments.length > MAX_SEGMENTS) {
        return null;
    }
    if ((kind === 'del' && (old === null || next !== null)) || (kind === 'ins' && (old !== null || next === null)) || (kind === 'eq' && (old === null || next === null))) {
        return null;
    }
    const parsed: (readonly [SegmentClass, string])[] = [];
    let chars = 0;
    for (const item of segments) {
        const seg = segment(item);
        if (seg === null || (kind === 'eq' && seg[0] !== 't') || (kind === 'del' && seg[0] === 'a') || (kind === 'ins' && seg[0] === 'd')) {
            return null;
        }
        chars += seg[1].length;
        parsed.push(seg);
    }
    if (chars > MAX_LINE_CHARS) {
        return null;
    }
    return { kind, old, new: next, segments: parsed, cut };
}

function hunk(value: unknown, budget: { lines: number }): DiffHunk | null {
    const fields = record(value);
    if (fields === null || !exact(fields, ['old_start', 'old_count', 'new_start', 'new_count', 'lines'])) {
        return null;
    }
    const { old_start: oldStart, old_count: oldCount, new_start: newStart, new_count: newCount, lines } = fields;
    if (!count(oldStart, MAX_LINE_NUMBER) || !count(oldCount, MAX_LINE_NUMBER) || !count(newStart, MAX_LINE_NUMBER) || !count(newCount, MAX_LINE_NUMBER) || !Array.isArray(lines)) {
        return null;
    }
    budget.lines += lines.length;
    if (budget.lines > MAX_DIFF_LINES) {
        return null;
    }
    const parsed: DiffLine[] = [];
    for (const item of lines) {
        const entry = line(item);
        if (entry === null) {
            return null;
        }
        parsed.push(entry);
    }
    return { oldStart, oldCount, newStart, newCount, lines: parsed };
}

export function parseDiff(json: string, from: number, to: number): Diff | null {
    if (json.length > MAX_DIFF_JSON_CHARS) {
        return null;
    }
    let value: unknown;
    try {
        value = JSON.parse(json);
    } catch {
        return null;
    }
    const fields = record(value);
    if (fields === null || !exact(fields, ['from', 'to', 'mode', 'identical', 'stats', 'hunks', 'truncated'])) {
        return null;
    }
    const stats = record(fields['stats']);
    const { mode, identical, hunks, truncated } = fields;
    if (
        fields['from'] !== from ||
        fields['to'] !== to ||
        !revisionNumber(from) ||
        !revisionNumber(to) ||
        from >= to ||
        (mode !== 'lines' && mode !== 'coarse') ||
        typeof identical !== 'boolean' ||
        typeof truncated !== 'boolean' ||
        stats === null ||
        !exact(stats, ['added', 'removed', 'unchanged']) ||
        !count(stats['added'], MAX_LINE_NUMBER) ||
        !count(stats['removed'], MAX_LINE_NUMBER) ||
        !count(stats['unchanged'], MAX_LINE_NUMBER) ||
        !Array.isArray(hunks) ||
        (identical && hunks.length > 0)
    ) {
        return null;
    }
    const budget = { lines: 0 };
    const parsed: DiffHunk[] = [];
    for (const item of hunks) {
        const entry = hunk(item, budget);
        if (entry === null) {
            return null;
        }
        parsed.push(entry);
    }
    return { from, to, mode, identical, added: stats['added'], removed: stats['removed'], unchanged: stats['unchanged'], hunks: parsed, truncated };
}

export function parseDiffRequest(data: unknown): DiffRequest | null {
    const fields = record(data);
    if (fields === null || !exact(fields, ['type', 'old', 'new', 'from', 'to']) || fields['type'] !== 'diff') {
        return null;
    }
    const { old, new: next, from, to } = fields;
    if (typeof old !== 'string' || typeof next !== 'string' || old.length > MAX_TEXT_CHARS || next.length > MAX_TEXT_CHARS || !revisionNumber(from) || !revisionNumber(to) || from >= to) {
        return null;
    }
    return { type: 'diff', old, new: next, from, to };
}
