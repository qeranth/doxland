import type { Fetcher } from '../lib/http';

export interface FetchCall {
    readonly url: string;
    readonly init: RequestInit;
}

export type Reply = Response | Error | (() => Response | Error | Promise<Response>);

export interface ScriptedFetch {
    readonly fetcher: Fetcher;
    readonly calls: FetchCall[];
    reply(...replies: Reply[]): void;
}

export function jsonResponse(body: unknown, init: ResponseInit = {}): Response {
    const headers = new Headers(init.headers);
    if (!headers.has('content-type')) {
        headers.set('content-type', 'application/json');
    }
    return new Response(typeof body === 'string' ? body : JSON.stringify(body), { status: 200, ...init, headers });
}

export function scriptedFetch(fallback: Reply = () => new Error('no reply scripted')): ScriptedFetch {
    const queue: Reply[] = [];
    const calls: FetchCall[] = [];
    const fetcher: Fetcher = async (url, init) => {
        calls.push({ url, init });
        const next = queue.shift() ?? fallback;
        const value = typeof next === 'function' ? await next() : next;
        if (value instanceof Error) {
            throw value;
        }
        return value;
    };
    return {
        fetcher,
        calls,
        reply: (...replies) => {
            queue.push(...replies);
        },
    };
}
