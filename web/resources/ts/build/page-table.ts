import { createHash } from 'node:crypto';

export const PAGE_MODULES = ['paste-new', 'paste-view', 'account', 'messages', 'crew', 'live', 'verify', 'order', 'inbox', 'friends', 'groups'] as const;
export const TABLE_PLACEHOLDER = '__DOXLAND_PAGE_TABLE__';

export interface BundleChunk {
    readonly fileName: string;
    readonly name: string;
    readonly isEntry: boolean;
    readonly isDynamicEntry: boolean;
    readonly facadeModuleId: string | null;
    readonly imports: readonly string[];
    readonly dynamicImports: readonly string[];
    readonly code: string;
}

export interface TableSpec {
    readonly entry: string;
    readonly deps: readonly string[];
}

export interface BuiltTable {
    readonly pages: Readonly<Record<string, TableSpec>>;
    readonly lazy: Readonly<Record<string, TableSpec>>;
    readonly sri: Readonly<Record<string, string>>;
}

const LAZY_NAME = /^[a-z][a-z0-9-]{0,31}$/;

export function sriOf(code: string): string {
    return `sha384-${createHash('sha384').update(code).digest('base64')}`;
}

function closure(start: string, chunks: ReadonlyMap<string, BundleChunk>, shell: string): string[] {
    const seen = new Set<string>();
    const pending = [...(chunks.get(start)?.imports ?? [])];
    while (pending.length > 0) {
        const file = pending.pop();
        if (file === undefined || seen.has(file)) {
            continue;
        }
        if (file === shell) {
            throw new Error(`${start} imports the shell entry, which would make the page table circular`);
        }
        seen.add(file);
        pending.push(...(chunks.get(file)?.imports ?? []));
    }
    return [...seen].sort();
}

export function pageModuleOf(facade: string | null, root: string): string | null {
    if (facade === null) {
        return null;
    }
    const prefix = `${root}/resources/ts/pages/`;
    return facade.startsWith(prefix) && facade.endsWith('.ts') ? facade.slice(prefix.length, -3) : null;
}

export function buildTable(chunks: readonly BundleChunk[], shellFile: string, base: string, root: string, pages: readonly string[]): BuiltTable {
    const byFile = new Map(chunks.map((chunk) => [chunk.fileName, chunk]));
    const url = (file: string): string => `${base}${file}`;
    const sri: Record<string, string> = {};
    const pageSpecs: Record<string, TableSpec> = {};
    const lazySpecs: Record<string, TableSpec> = {};
    for (const chunk of chunks) {
        if (chunk.fileName === shellFile) {
            continue;
        }
        if (chunk.imports.includes(shellFile) || chunk.dynamicImports.includes(shellFile)) {
            throw new Error(`${chunk.fileName} imports the shell entry, which would make the page table circular`);
        }
        sri[url(chunk.fileName)] = sriOf(chunk.code);
        const page = pageModuleOf(chunk.facadeModuleId, root);
        if (page !== null && chunk.isEntry) {
            pageSpecs[page] = { entry: url(chunk.fileName), deps: closure(chunk.fileName, byFile, shellFile).map(url) };
        }
    }
    const dynamicTargets = new Set(chunks.flatMap((chunk) => chunk.dynamicImports));
    for (const file of [...dynamicTargets].sort()) {
        const chunk = byFile.get(file);
        if (chunk === undefined) {
            throw new Error(`dynamic import target ${file} is not a built chunk`);
        }
        if (!LAZY_NAME.test(chunk.name)) {
            throw new Error(`lazy chunk name ${chunk.name} is not a page table name`);
        }
        if (Object.hasOwn(lazySpecs, chunk.name)) {
            throw new Error(`two lazy chunks share the name ${chunk.name}`);
        }
        lazySpecs[chunk.name] = { entry: url(file), deps: closure(file, byFile, shellFile).map(url) };
    }
    for (const page of pages) {
        if (!Object.hasOwn(pageSpecs, page)) {
            throw new Error(`page module ${page} was not built`);
        }
    }
    return { pages: pageSpecs, lazy: lazySpecs, sri };
}

export function patchShell(code: string, table: BuiltTable): string {
    const literal = JSON.stringify(JSON.stringify(table));
    const quoted = [`'${TABLE_PLACEHOLDER}'`, `"${TABLE_PLACEHOLDER}"`, `\`${TABLE_PLACEHOLDER}\``];
    const found = quoted.filter((needle) => code.includes(needle));
    const needle = found[0];
    if (found.length !== 1 || needle === undefined || code.split(needle).length !== 2) {
        throw new Error('the shell entry must carry the page table placeholder exactly once');
    }
    return code.replace(needle, () => literal);
}

export function hashedName(fileName: string, code: string): string {
    const match = /^(assets\/[A-Za-z0-9._]+?)-[A-Za-z0-9_-]{8}\.js$/.exec(fileName);
    if (match === null) {
        throw new Error(`unexpected shell entry file name ${fileName}`);
    }
    return `${match[1] ?? 'assets/common'}-${createHash('sha256').update(code).digest('base64url').slice(0, 8)}.js`;
}
