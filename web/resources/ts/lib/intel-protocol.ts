import { isLanguage, LIMITS, parseDetection, VIEWS, type Detection, type View } from './intel-model';

export interface AnalyzeRequest {
    readonly type: 'analyze';
    readonly text: string;
    readonly title: string;
    readonly syntax: string;
    readonly view: View;
    readonly highlight: boolean;
}

export interface DetectRequest {
    readonly type: 'detect';
    readonly text: string;
    readonly title: string;
}

export type IntelRequest = AnalyzeRequest | DetectRequest;

export type FailureCode = 'input' | 'engine';

export type IntelReply = { readonly type: 'document'; readonly json: string } | ({ readonly type: 'detection' } & Detection) | { readonly type: 'failed'; readonly code: FailureCode };

type Json = Readonly<Record<string, unknown>>;

function record(value: unknown, keys: readonly string[]): Json | null {
    if (typeof value !== 'object' || value === null || Array.isArray(value)) {
        return null;
    }
    const object = value as Json;
    const own = Object.keys(object);
    return own.length === keys.length && keys.every((key) => Object.hasOwn(object, key)) ? object : null;
}

function text(value: unknown, max: number): value is string {
    return typeof value === 'string' && value.length <= max;
}

export function inputFits(content: string, title: string): boolean {
    return content.length <= LIMITS.contentChars && title.length <= LIMITS.titleChars;
}

export function parseIntelRequest(data: unknown): IntelRequest | null {
    const type = typeof data === 'object' && data !== null ? Reflect.get(data, 'type') : undefined;
    if (type === 'analyze') {
        const object = record(data, ['type', 'text', 'title', 'syntax', 'view', 'highlight']);
        if (object === null || !text(object['text'], LIMITS.contentChars) || !text(object['title'], LIMITS.titleChars) || typeof object['highlight'] !== 'boolean') {
            return null;
        }
        const syntax = object['syntax'];
        const view = object['view'];
        if ((syntax !== '' && !isLanguage(syntax)) || typeof syntax !== 'string' || typeof view !== 'string' || !(VIEWS as readonly string[]).includes(view)) {
            return null;
        }
        return { type, text: object['text'], title: object['title'], syntax, view: view as View, highlight: object['highlight'] };
    }
    if (type === 'detect') {
        const object = record(data, ['type', 'text', 'title']);
        if (object === null || !text(object['text'], LIMITS.contentChars) || !text(object['title'], LIMITS.titleChars)) {
            return null;
        }
        return { type, text: object['text'], title: object['title'] };
    }
    return null;
}

export function readIntelReply(data: unknown): IntelReply | null {
    const type = typeof data === 'object' && data !== null ? Reflect.get(data, 'type') : undefined;
    if (type === 'document') {
        const object = record(data, ['type', 'json']);
        return object !== null && text(object['json'], LIMITS.documentJson) ? { type, json: object['json'] } : null;
    }
    if (type === 'detection') {
        const object = record(data, ['type', 'syntax', 'confidence', 'source']);
        const detection = object === null ? null : parseDetection({ syntax: object['syntax'], confidence: object['confidence'], source: object['source'] });
        return detection === null ? null : { type, ...detection };
    }
    if (type === 'failed') {
        const object = record(data, ['type', 'code']);
        const code = object?.['code'];
        return code === 'input' || code === 'engine' ? { type, code } : null;
    }
    return null;
}

export interface IntelEngine {
    analyze_json(content: string, title: string, syntax: string, view: string, highlight: boolean): string;
    detect_syntax_json(title: string, content: string): string;
}

export const INPUT_FAILED: IntelReply = { type: 'failed', code: 'input' };
export const ENGINE_FAILED: IntelReply = { type: 'failed', code: 'engine' };

export function runIntel(engine: IntelEngine, request: IntelRequest): IntelReply {
    try {
        if (request.type === 'analyze') {
            const json = engine.analyze_json(request.text, request.title, request.syntax, request.view, request.highlight);
            return json.length <= LIMITS.documentJson ? { type: 'document', json } : ENGINE_FAILED;
        }
        const detection = parseDetection(JSON.parse(engine.detect_syntax_json(request.title, request.text)));
        return detection === null ? ENGINE_FAILED : { type: 'detection', ...detection };
    } catch {
        return ENGINE_FAILED;
    }
}
