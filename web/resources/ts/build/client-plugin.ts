import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, readFileSync, writeFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { brotliCompressSync, constants } from 'node:zlib';
import { build, type Plugin, type ResolvedConfig, type Rolldown } from 'vite';

import { buildTable, hashedName, patchShell } from './page-table.ts';

export const ASSETS_MODULE = 'virtual:doxland-client-assets';
export const RESOLVED_ASSETS = `\0${ASSETS_MODULE}`;
const FORBIDDEN = /\binnerHTML\b|\bouterHTML\b|\binsertAdjacentHTML\b|\bdocument\.write(?:ln)?\b|\beval\s*\(|\bnew\s+Function\b|\bset(?:Timeout|Interval)\(\s*["'`]/;
const WASM_GLUE = /__wbindgen_|__wbg_/;
const RELEASE = /^[0-9A-Za-z][0-9A-Za-z.+_-]{0,63}$/;
const COMMIT = /^[0-9a-f]{40}$/;
const EPOCH = /^[1-9][0-9]{0,11}$/;

export type WasmModule = { readonly kind: 'bindgen'; readonly glue: string; readonly aliases: readonly string[]; readonly exports: readonly string[] } | { readonly kind: 'plain'; readonly exports: readonly string[] };

export interface PinnedWorker {
    readonly exportName: string;
    readonly stem: string;
    readonly entry: string;
    readonly wasm: string;
    readonly module: WasmModule;
    readonly optional?: boolean;
}

export function workerAbsent(worker: PinnedWorker): boolean {
    return worker.optional === true && !existsSync(worker.wasm) && (worker.module.kind === 'plain' || !existsSync(worker.module.glue));
}

export interface ClientPluginOptions {
    readonly repo: string;
    readonly workers: readonly PinnedWorker[];
    readonly shellEntry: string;
    readonly pages: readonly string[];
}

const COMPRESSIBLE = /\.(?:js|css|wasm)$/;

export function brotli(bytes: Uint8Array | string): Buffer {
    const input = typeof bytes === 'string' ? Buffer.from(bytes, 'utf8') : Buffer.from(bytes);
    return brotliCompressSync(input, { params: { [constants.BROTLI_PARAM_QUALITY]: 11, [constants.BROTLI_PARAM_LGWIN]: 24, [constants.BROTLI_PARAM_SIZE_HINT]: input.length } });
}

export interface AssetRef {
    readonly url: string;
    readonly integrity: string;
}

export interface IntegrityAsset {
    readonly path: string;
    readonly sha256: string;
    readonly sri: string;
}

export interface IntegrityManifest {
    readonly version: string;
    readonly commit: string;
    readonly built_at: string;
    readonly assets: readonly IntegrityAsset[];
    readonly digest: string;
}

export interface Release {
    readonly version: string;
    readonly commit: string;
    readonly epoch: number;
}

export function sri(bytes: Uint8Array | string): string {
    return `sha384-${createHash('sha384').update(bytes).digest('base64')}`;
}

export function sha256(bytes: Uint8Array | string): string {
    return createHash('sha256').update(bytes).digest('hex');
}

export function contentFileName(stem: string, extension: string, bytes: Uint8Array | string): string {
    return `assets/${stem}-${createHash('sha256').update(bytes).digest('base64url').slice(0, 12)}.${extension}`;
}

export function integrityDigest(assets: readonly IntegrityAsset[]): string {
    return sha256(assets.map((asset) => `${asset.sha256} ${asset.path}\n`).join(''));
}

export function integrityManifest(release: Release, files: ReadonlyMap<string, Uint8Array | string>): IntegrityManifest {
    const assets = [...files.entries()]
        .map(([path, bytes]) => ({ path, sha256: sha256(bytes), sri: sri(bytes) }))
        .sort((a, b) => (a.path < b.path ? -1 : a.path > b.path ? 1 : 0));
    return {
        version: release.version,
        commit: release.commit,
        built_at: new Date(release.epoch * 1000).toISOString().replace('.000Z', 'Z'),
        assets,
        digest: integrityDigest(assets),
    };
}

function git(repo: string, args: readonly string[]): string {
    return execFileSync('git', ['-C', repo, ...args], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] }).trim();
}

export function readRelease(repo: string, env: Readonly<Record<string, string | undefined>>): Release {
    const commit = env['DOXLAND_COMMIT'] ?? git(repo, ['rev-parse', 'HEAD']);
    const epochText = env['SOURCE_DATE_EPOCH'] ?? git(repo, ['log', '-1', '--format=%ct']);
    const version = env['DOXLAND_RELEASE'] ?? git(repo, ['describe', '--tags', '--always', '--abbrev=12', '--dirty']);
    if (!COMMIT.test(commit) || !EPOCH.test(epochText) || !RELEASE.test(version)) {
        throw new Error('release metadata is malformed (DOXLAND_COMMIT, SOURCE_DATE_EPOCH, DOXLAND_RELEASE)');
    }
    return { version, commit, epoch: Number(epochText) };
}

export function forbiddenSink(code: string): string | null {
    return FORBIDDEN.exec(code)?.[0] ?? null;
}

export function plainModuleMatches(bytes: Uint8Array, names: readonly string[]): boolean {
    try {
        const module = new WebAssembly.Module(Uint8Array.from(bytes));
        const exports = WebAssembly.Module.exports(module)
            .map((item) => item.name)
            .sort();
        const wanted = [...names].sort();
        return WebAssembly.Module.imports(module).length === 0 && exports.length === wanted.length && exports.every((name, index) => name === wanted[index]);
    } catch {
        return false;
    }
}

export function moduleReady(worker: PinnedWorker): boolean {
    if (!existsSync(worker.wasm)) {
        return false;
    }
    return worker.module.kind === 'plain' ? plainModuleMatches(readFileSync(worker.wasm), worker.module.exports) : glueExports(worker.module.glue, worker.module.exports);
}

export function glueExports(glue: string, names: readonly string[]): boolean {
    if (!existsSync(glue)) {
        return false;
    }
    const source = readFileSync(glue, 'utf8');
    return names.every((name) => new RegExp(`^export function ${name}\\(|^export class ${name} |^export \\{[^}]*\\b${name}\\b`, 'm').test(source));
}

function aliasesOf(module: WasmModule): { readonly find: string; readonly replacement: string }[] {
    return module.kind === 'bindgen' ? module.aliases.map((find) => ({ find, replacement: module.glue })) : [];
}

async function bundleWorker(config: ResolvedConfig, worker: PinnedWorker, wasm: AssetRef): Promise<string> {
    const entry = resolve(config.root, worker.entry);
    const result = await build({
        configFile: false,
        root: config.root,
        mode: config.mode,
        logLevel: 'warn',
        publicDir: false,
        resolve: { alias: aliasesOf(worker.module) },
        define: { __DOXLAND_WASM__: JSON.stringify(wasm) },
        build: {
            write: false,
            target: 'es2022',
            minify: true,
            sourcemap: false,
            modulePreload: false,
            reportCompressedSize: false,
            copyPublicDir: false,
            emptyOutDir: false,
            assetsInlineLimit: 0,
            rolldownOptions: {
                input: entry,
                output: { format: 'es', codeSplitting: false, entryFileNames: 'worker.js' },
            },
        },
    });
    const outputs = (Array.isArray(result) ? result : [result]).flatMap((item) => ('output' in item ? item.output : []));
    const chunks = outputs.filter((item): item is Rolldown.OutputChunk => item.type === 'chunk');
    const [chunk] = chunks;
    if (chunk === undefined || chunks.length !== 1) {
        throw new Error(`${entry} must bundle into exactly one file`);
    }
    if (/(?:^|[;}\s])import\s*[\s{*"'(]|\bimport\.meta\b/.test(chunk.code)) {
        throw new Error(`${entry} still imports modules after bundling`);
    }
    return chunk.code;
}

function bytesOf(item: Rolldown.OutputChunk | Rolldown.OutputAsset): Uint8Array | string {
    return item.type === 'chunk' ? item.code : item.source;
}

export function doxlandClient(options: ClientPluginOptions): Plugin {
    let config: ResolvedConfig | null = null;
    let release: Release | null = null;
    const workerFiles = new Set<string>();
    return {
        name: 'doxland-client',
        apply: 'build',
        enforce: 'post',
        configResolved(resolved) {
            config = resolved;
            release = readRelease(options.repo, process.env);
        },
        resolveId(id) {
            return id === ASSETS_MODULE ? RESOLVED_ASSETS : null;
        },
        async load(id) {
            if (id !== RESOLVED_ASSETS) {
                return null;
            }
            if (config === null) {
                this.error('configuration not resolved');
            }
            const lines: string[] = [];
            for (const worker of options.workers) {
                if (workerAbsent(worker)) {
                    this.warn(`${worker.wasm} is not built, so ${worker.exportName} is null in this build`);
                    lines.push(`export const ${worker.exportName} = null;`);
                    continue;
                }
                if (!moduleReady(worker)) {
                    this.error(`${worker.wasm} is missing or incomplete; run npm run wasm`);
                }
                const wasmBytes = readFileSync(worker.wasm);
                const wasmFile = contentFileName(worker.stem, 'wasm', wasmBytes);
                this.emitFile({ type: 'asset', fileName: wasmFile, source: wasmBytes });
                const code = await bundleWorker(config, worker, { url: `${config.base}${wasmFile}`, integrity: sri(wasmBytes) });
                const workerFile = contentFileName(`${worker.stem}.worker`, 'js', code);
                this.emitFile({ type: 'asset', fileName: workerFile, source: code });
                workerFiles.add(workerFile);
                const ref: AssetRef = { url: `${config.base}${workerFile}`, integrity: sri(code) };
                lines.push(`export const ${worker.exportName} = Object.freeze(${JSON.stringify(ref)});`);
            }
            return lines.join('\n');
        },
        generateBundle: {
            order: 'post',
            handler(_, bundle) {
                if (config === null || release === null) {
                    this.error('configuration not resolved');
                }
                const shellId = resolve(config.root, options.shellEntry);
                const chunks = Object.values(bundle).filter((item): item is Rolldown.OutputChunk => item.type === 'chunk');
                const shell = chunks.find((chunk) => chunk.isEntry && chunk.facadeModuleId === shellId);
                if (shell === undefined) {
                    this.error(`${options.shellEntry} was not built`);
                }
                const oldShell = shell.fileName;
                const table = buildTable(
                    chunks.map((chunk) => ({ fileName: chunk.fileName, name: chunk.name, isEntry: chunk.isEntry, isDynamicEntry: chunk.isDynamicEntry, facadeModuleId: chunk.facadeModuleId, imports: chunk.imports, dynamicImports: chunk.dynamicImports, code: chunk.code })),
                    oldShell,
                    config.base,
                    config.root,
                    options.pages,
                );
                const patched = patchShell(shell.code, table);
                const newShell = hashedName(oldShell, patched);
                delete bundle[oldShell];
                this.emitFile({ type: 'asset', fileName: newShell, source: patched });
                const files = new Map<string, Uint8Array | string>();
                for (const item of Object.values(bundle)) {
                    if (item.fileName === 'manifest.json' || item.fileName === 'integrity.json') {
                        continue;
                    }
                    const bytes = bytesOf(item);
                    if (item.fileName.endsWith('.js')) {
                        const text = typeof bytes === 'string' ? bytes : new TextDecoder().decode(bytes);
                        const sink = forbiddenSink(text);
                        if (sink !== null) {
                            this.error(`${item.fileName} contains the forbidden sink ${sink}`);
                        }
                        if (!workerFiles.has(item.fileName) && WASM_GLUE.test(text)) {
                            this.error(`${item.fileName} carries WebAssembly glue outside a pinned worker`);
                        }
                    }
                    files.set(`${config.base}${item.fileName}`, bytes);
                }
                files.set(`${config.base}${newShell}`, patched);
                const manifest = bundle['manifest.json'];
                if (manifest === undefined || manifest.type !== 'asset') {
                    this.error('manifest.json was not produced');
                }
                const parsed: unknown = JSON.parse(typeof manifest.source === 'string' ? manifest.source : new TextDecoder().decode(manifest.source));
                if (typeof parsed !== 'object' || parsed === null) {
                    this.error('manifest.json is malformed');
                }
                const shellEntry: unknown = Reflect.get(parsed, options.shellEntry);
                if (typeof shellEntry !== 'object' || shellEntry === null || Reflect.get(shellEntry, 'file') !== oldShell) {
                    this.error('manifest.json does not name the shell entry');
                }
                Reflect.set(shellEntry, 'file', newShell);
                const sorted: Record<string, unknown> = {};
                for (const key of Object.keys(parsed).sort()) {
                    const entry: unknown = Reflect.get(parsed, key);
                    const file: unknown = typeof entry === 'object' && entry !== null ? Reflect.get(entry, 'file') : undefined;
                    const bytes = typeof file === 'string' ? files.get(`${config.base}${file}`) : undefined;
                    if (typeof entry !== 'object' || entry === null || bytes === undefined) {
                        this.error(`manifest entry ${key} has no built file`);
                    }
                    sorted[key] = { ...entry, integrity: sri(bytes) };
                }
                manifest.source = `${JSON.stringify(sorted, null, 2)}\n`;
                this.emitFile({ type: 'asset', fileName: 'integrity.json', source: `${JSON.stringify(integrityManifest(release, files), null, 2)}\n` });
            },
        },
        writeBundle(outputOptions, bundle) {
            const dir = outputOptions.dir;
            if (dir === undefined) {
                this.error('the output directory is not set');
            }
            for (const item of Object.values(bundle)) {
                if (COMPRESSIBLE.test(item.fileName)) {
                    writeFileSync(resolve(dir, `${item.fileName}.br`), brotli(bytesOf(item)));
                }
            }
        },
    };
}
