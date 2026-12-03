export interface GraphNode {
    readonly importedIds: readonly string[];
}

export type GraphReader = (id: string) => GraphNode | null;

export const SITE_CHUNK = 'site';
export const KIT_CHUNK = 'kit';

const RUNTIME = /(?:^|[\\/])(?:vite[\\/]preload-helper|rolldown[\\/]runtime)(?:\.js)?$|^\0(?:vite\/preload-helper|rolldown\/runtime)/;

export function cleanId(id: string): string {
    const query = id.indexOf('?');
    return query === -1 ? id : id.slice(0, query);
}

export function isRuntimeModule(id: string): boolean {
    return RUNTIME.test(cleanId(id));
}

export function staticClosure(entry: string, read: GraphReader, limit = 10_000): ReadonlySet<string> {
    const seen = new Set<string>();
    const pending = [entry];
    while (pending.length > 0) {
        const id = pending.pop();
        if (id === undefined || seen.has(id)) {
            continue;
        }
        if (seen.size >= limit) {
            throw new Error(`the static import graph of ${entry} exceeds ${String(limit)} modules`);
        }
        seen.add(id);
        const node = read(id);
        if (node !== null) {
            pending.push(...node.importedIds);
        }
    }
    return seen;
}

export interface ManifestChunk {
    readonly file?: string;
    readonly imports?: readonly string[];
    readonly isEntry?: boolean;
}

export function pageScripts(manifest: Readonly<Record<string, ManifestChunk>>, siteEntry: string, pageEntry: string): readonly string[] {
    const files = new Set<string>();
    const done = new Set<string>();
    const open = new Set<string>();
    const visit = (key: string): void => {
        if (done.has(key)) {
            return;
        }
        const chunk = manifest[key];
        if (chunk === undefined || open.has(key)) {
            throw new Error(`manifest entry ${key} is missing or its imports cycle`);
        }
        open.add(key);
        if (chunk.file !== undefined && chunk.file.endsWith('.js')) {
            files.add(chunk.file);
        }
        for (const next of chunk.imports ?? []) {
            visit(next);
        }
        open.delete(key);
        done.add(key);
    };
    visit(siteEntry);
    visit(pageEntry);
    return [...files].sort();
}

export class SiteChunker {
    private closure: ReadonlySet<string> | null = null;

    constructor(
        private readonly entry: string,
        private readonly siteModules: readonly string[] = [],
    ) {}

    nameFor(id: string, read: GraphReader): string | null {
        if (isRuntimeModule(id) || this.siteModules.includes(id)) {
            return SITE_CHUNK;
        }
        if (cleanId(id) === this.entry) {
            return null;
        }
        this.closure ??= staticClosure(this.entry, read);
        return this.closure.has(cleanId(id)) || this.closure.has(id) ? SITE_CHUNK : null;
    }
}
