import { E2eFailure } from './e2e-codes';

export interface PinnedAsset {
    readonly url: string;
    readonly integrity: string;
}

const WASM_PATH = /^\/build\/assets\/[A-Za-z0-9._-]+\.wasm$/;
const SRI = /^sha384-[A-Za-z0-9+/]{64}$/;
export const MAX_WASM_BYTES = 8_388_608;

export type Fetcher = (input: string, init: RequestInit) => Promise<Response>;

export function pinnedWasmUrl(asset: PinnedAsset, origin: string): string {
    let url: URL;
    try {
        url = new URL(asset.url, origin);
    } catch {
        throw new E2eFailure('unsupported');
    }
    if (url.origin !== origin || !WASM_PATH.test(url.pathname) || url.search !== '' || url.hash !== '' || url.username !== '' || url.password !== '' || !SRI.test(asset.integrity)) {
        throw new E2eFailure('unsupported');
    }
    return url.href;
}

export async function loadPinnedWasm(asset: PinnedAsset, origin: string, fetcher: Fetcher = fetch): Promise<ArrayBuffer> {
    const url = pinnedWasmUrl(asset, origin);
    try {
        const response = await fetcher(url, { integrity: asset.integrity, credentials: 'same-origin', mode: 'same-origin', redirect: 'error', referrerPolicy: 'no-referrer', cache: 'default' });
        if (!response.ok) {
            throw new E2eFailure('unsupported');
        }
        const bytes = await response.arrayBuffer();
        if (bytes.byteLength === 0 || bytes.byteLength > MAX_WASM_BYTES) {
            throw new E2eFailure('unsupported');
        }
        return bytes;
    } catch {
        throw new E2eFailure('unsupported');
    }
}
