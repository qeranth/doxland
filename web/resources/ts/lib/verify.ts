import { el, query, queryAll } from './dom';
import { t, tn } from './i18n';

export interface VerifyAsset {
    readonly path: string;
    readonly sha256: string;
    readonly sri: string;
    readonly result: HTMLElement | null;
}

export type Fetcher = (input: string, init: RequestInit) => Promise<Response>;

const PATH = /^\/build\/(?:[A-Za-z0-9_-][A-Za-z0-9._-]*\/)*[A-Za-z0-9_-][A-Za-z0-9._-]*$/;
const HEX = /^[0-9a-f]{64}$/;
const SRI = /^sha384-[A-Za-z0-9+/]{64}$/;
const MAX_ASSETS = 512;
const MAX_ASSET_BYTES = 16_777_216;
const PARALLEL = 4;

function hex(buffer: ArrayBuffer): string {
    return Array.from(new Uint8Array(buffer), (byte) => byte.toString(16).padStart(2, '0')).join('');
}

function base64(buffer: ArrayBuffer): string {
    let binary = '';
    for (const byte of new Uint8Array(buffer)) {
        binary += String.fromCharCode(byte);
    }
    return btoa(binary);
}

export function readAssets(table: HTMLElement): VerifyAsset[] | null {
    const rows = queryAll(table, 'tr[data-verify-path]', HTMLTableRowElement);
    if (rows.length === 0 || rows.length > MAX_ASSETS) {
        return null;
    }
    const out: VerifyAsset[] = [];
    for (const row of rows) {
        const path = row.dataset['verifyPath'] ?? '';
        const sha256 = row.dataset['sha256'] ?? '';
        const sri = row.dataset['sri'] ?? '';
        if (!PATH.test(path) || path.includes('..') || !HEX.test(sha256) || !SRI.test(sri)) {
            return null;
        }
        out.push({ path, sha256, sri, result: query(row, '[data-verify-result]', HTMLElement) });
    }
    return out;
}

export async function manifestDigest(subtle: SubtleCrypto, assets: readonly VerifyAsset[]): Promise<string> {
    const lines = assets.map((asset) => `${asset.sha256} ${asset.path}\n`).join('');
    return hex(await subtle.digest('SHA-256', new TextEncoder().encode(lines)));
}

export type AssetOutcome = 'ok' | 'mismatch' | 'unreachable';

export async function checkAsset(subtle: SubtleCrypto, fetcher: Fetcher, asset: VerifyAsset): Promise<AssetOutcome> {
    let bytes: ArrayBuffer;
    try {
        const response = await fetcher(asset.path, { cache: 'no-store', credentials: 'same-origin', mode: 'same-origin', redirect: 'error', referrerPolicy: 'no-referrer' });
        if (!response.ok) {
            return 'unreachable';
        }
        bytes = await response.arrayBuffer();
    } catch {
        return 'unreachable';
    }
    if (bytes.byteLength > MAX_ASSET_BYTES) {
        return 'mismatch';
    }
    const [sha256, sha384] = await Promise.all([subtle.digest('SHA-256', bytes), subtle.digest('SHA-384', bytes)]);
    return hex(sha256) === asset.sha256 && `sha384-${base64(sha384)}` === asset.sri ? 'ok' : 'mismatch';
}

export interface PageResource {
    readonly kind: 'script' | 'style' | 'preload';
    readonly path: string;
    readonly integrity: string;
}

export function pageResources(doc: Document, origin: string = location.origin): PageResource[] {
    const out: PageResource[] = [];
    const add = (kind: PageResource['kind'], url: string, integrity: string): void => {
        try {
            const parsed = new URL(url, origin);
            out.push({ kind, path: parsed.origin === origin ? parsed.pathname : parsed.href, integrity });
        } catch {
            out.push({ kind, path: url, integrity });
        }
    };
    for (const script of doc.querySelectorAll('script[src]')) {
        if (script instanceof HTMLScriptElement) {
            add('script', script.getAttribute('src') ?? '', script.getAttribute('integrity') ?? '');
        }
    }
    for (const link of doc.querySelectorAll('link[href]')) {
        if (!(link instanceof HTMLLinkElement)) {
            continue;
        }
        const rel = link.rel.toLowerCase();
        if (rel === 'stylesheet' || rel === 'modulepreload' || rel === 'preload') {
            add(rel === 'stylesheet' ? 'style' : 'preload', link.getAttribute('href') ?? '', link.getAttribute('integrity') ?? '');
        }
    }
    return out;
}

export interface VerifyReport {
    readonly digest: boolean;
    readonly failed: number;
    readonly page: number;
}

function mark(node: HTMLElement | null, outcome: AssetOutcome): void {
    if (node === null) {
        return;
    }
    node.textContent = outcome === 'ok' ? t('verifyOk') : outcome === 'mismatch' ? t('verifyMismatch') : t('verifyUnreachable');
    node.classList.toggle('danger', outcome !== 'ok');
}

function status(node: HTMLElement | null, type: 'ok' | 'error' | 'info', text: string): void {
    if (node === null) {
        return;
    }
    node.className = `notice notice-${type}`;
    node.setAttribute('role', type === 'error' ? 'alert' : 'status');
    node.textContent = `${type === 'ok' ? '[+]' : type === 'error' ? '[!]' : '[*]'} ${text}`;
}

export async function runVerify(root: Document, subtle: SubtleCrypto | null, fetcher: Fetcher): Promise<VerifyReport | null> {
    const table = query(root, '[data-verify-assets]', HTMLElement);
    const statusNode = query(root, '[data-verify-status]', HTMLElement);
    const pageList = query(root, '[data-verify-page]', HTMLElement);
    const digestNode = query(root, '#verify-digest', HTMLElement);
    if (table === null) {
        return null;
    }
    if (subtle === null) {
        status(statusNode, 'error', t('verifyUnsupported'));
        return null;
    }
    const assets = readAssets(table);
    if (assets === null) {
        status(statusNode, 'error', t('verifyMalformed'));
        return null;
    }
    status(statusNode, 'info', t('verifyRunning'));
    const digest = (await manifestDigest(subtle, assets)) === (digestNode?.textContent.trim() ?? '');
    let failed = 0;
    let next = 0;
    const worker = async (): Promise<void> => {
        while (next < assets.length) {
            const asset = assets[next];
            next += 1;
            if (asset === undefined) {
                continue;
            }
            const outcome = await checkAsset(subtle, fetcher, asset);
            if (outcome !== 'ok') {
                failed += 1;
            }
            mark(asset.result, outcome);
        }
    };
    await Promise.all(Array.from({ length: Math.min(PARALLEL, assets.length) }, () => worker()));
    const known = new Map(assets.map((asset) => [asset.path, asset.sri]));
    let pageProblems = 0;
    const items: HTMLElement[] = [];
    for (const resource of pageResources(root)) {
        const expected = known.get(resource.path);
        const ok = expected !== undefined && resource.integrity !== '' && expected === resource.integrity;
        if (!ok) {
            pageProblems += 1;
        }
        items.push(el('li', { className: ok ? '' : 'danger', text: `${ok ? t('verifyOk') : t('verifyMismatch')} ${resource.kind} ${resource.path} ${resource.integrity === '' ? t('verifyNoIntegrity') : resource.integrity}` }));
    }
    pageList?.replaceChildren(...items);
    if (!digest) {
        status(statusNode, 'error', t('verifyDigestMismatch'));
    } else if (failed > 0 || pageProblems > 0) {
        status(statusNode, 'error', tn('verifySomeFailed', failed + pageProblems));
    } else {
        status(statusNode, 'ok', t('verifyAllOk'));
    }
    return { digest, failed, page: pageProblems };
}
