export interface FlatValue {
    readonly kind: 'string' | 'integer';
    readonly text: string;
}

export interface FlatLimits {
    readonly maxChars: number;
    readonly maxMembers: number;
    readonly key: RegExp;
    readonly maxStringBytes: number;
    readonly maxIntegerDigits: number;
}

const HEX4 = /^[0-9A-Fa-f]{4}$/;
const ESCAPES: Readonly<Record<string, string>> = { '"': '"', '\\': '\\', '/': '/', b: '\b', f: '\f', n: '\n', r: '\r', t: '\t' };

function wellFormed(text: string): boolean {
    for (let i = 0; i < text.length; i += 1) {
        const unit = text.charCodeAt(i);
        if (unit === 0) {
            return false;
        }
        if (unit >= 0xdc00 && unit <= 0xdfff) {
            return false;
        }
        if (unit >= 0xd800 && unit <= 0xdbff) {
            const next = text.charCodeAt(i + 1);
            if (!(next >= 0xdc00 && next <= 0xdfff)) {
                return false;
            }
            i += 1;
        }
    }
    return true;
}

class Reader {
    private position = 0;

    constructor(private readonly source: string) {}

    get done(): boolean {
        return this.position >= this.source.length;
    }

    skipSpace(): void {
        while (this.position < this.source.length) {
            const char = this.source[this.position];
            if (char !== ' ' && char !== '\t' && char !== '\n' && char !== '\r') {
                return;
            }
            this.position += 1;
        }
    }

    take(char: string): boolean {
        if (this.source[this.position] !== char) {
            return false;
        }
        this.position += 1;
        return true;
    }

    peek(): string | undefined {
        return this.source[this.position];
    }

    string(): string | null {
        if (!this.take('"')) {
            return null;
        }
        let out = '';
        while (this.position < this.source.length) {
            const char = this.source[this.position] ?? '';
            const code = char.charCodeAt(0);
            if (char === '"') {
                this.position += 1;
                return wellFormed(out) ? out : null;
            }
            if (code < 0x20) {
                return null;
            }
            if (char !== '\\') {
                out += char;
                this.position += 1;
                continue;
            }
            const escape = this.source[this.position + 1] ?? '';
            if (escape === 'u') {
                const hex = this.source.slice(this.position + 2, this.position + 6);
                if (!HEX4.test(hex)) {
                    return null;
                }
                out += String.fromCharCode(Number.parseInt(hex, 16));
                this.position += 6;
                continue;
            }
            const replacement = Object.hasOwn(ESCAPES, escape) ? ESCAPES[escape] : undefined;
            if (replacement === undefined) {
                return null;
            }
            out += replacement;
            this.position += 2;
        }
        return null;
    }

    integer(maxDigits: number): string | null {
        const start = this.position;
        if (this.take('0')) {
            return '0';
        }
        while (this.position < this.source.length) {
            const char = this.source[this.position] ?? '';
            if (char < '0' || char > '9') {
                break;
            }
            this.position += 1;
        }
        const digits = this.source.slice(start, this.position);
        return digits.length >= 1 && digits.length <= maxDigits ? digits : null;
    }
}

function byteLength(text: string): number {
    return new TextEncoder().encode(text).length;
}

export function parseFlatObject(source: string, limits: FlatLimits): ReadonlyMap<string, FlatValue> | null {
    if (source.length > limits.maxChars) {
        return null;
    }
    const reader = new Reader(source);
    const members = new Map<string, FlatValue>();
    reader.skipSpace();
    if (!reader.take('{')) {
        return null;
    }
    reader.skipSpace();
    if (!reader.take('}')) {
        for (;;) {
            reader.skipSpace();
            const key = reader.string();
            if (key === null || !limits.key.test(key) || members.has(key) || members.size >= limits.maxMembers) {
                return null;
            }
            reader.skipSpace();
            if (!reader.take(':')) {
                return null;
            }
            reader.skipSpace();
            let value: FlatValue | null = null;
            if (reader.peek() === '"') {
                const text = reader.string();
                value = text === null || byteLength(text) > limits.maxStringBytes ? null : { kind: 'string', text };
            } else {
                const digits = reader.integer(limits.maxIntegerDigits);
                value = digits === null ? null : { kind: 'integer', text: digits };
            }
            if (value === null) {
                return null;
            }
            members.set(key, value);
            reader.skipSpace();
            if (reader.take('}')) {
                break;
            }
            if (!reader.take(',')) {
                return null;
            }
        }
    }
    reader.skipSpace();
    return reader.done ? members : null;
}
