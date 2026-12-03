declare module 'virtual:doxland-text-glue' {
    export function initSync(module: { module: BufferSource }): unknown;
    export function diff_json(old: string, next: string, from: number, to: number): string;
}
