declare module 'virtual:doxland-intel-glue' {
    export function initSync(module: { module: BufferSource }): unknown;
    export function analyze_json(content: string, title: string, syntax: string, view: string, highlight: boolean): string;
    export function detect_syntax_json(title: string, content: string): string;
    export function engine_version(): number;
}
