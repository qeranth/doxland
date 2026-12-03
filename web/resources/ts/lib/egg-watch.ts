const KONAMI = ['ArrowUp', 'ArrowUp', 'ArrowDown', 'ArrowDown', 'ArrowLeft', 'ArrowRight', 'ArrowLeft', 'ArrowRight', 'b', 'a'];
const NAME = [...'doxland'];
const FIELDS = 'input, textarea, select, [contenteditable]:not([contenteditable="false"])';
const STORED = ['doxland:egg:font', 'doxland:egg:tagline'];

type Eggs = typeof import('./eggs');

function anyStored(): boolean {
    try {
        return typeof sessionStorage === 'object' && STORED.some((key) => sessionStorage.getItem(key) !== null);
    } catch {
        return false;
    }
}

export function endsWith(buffer: readonly string[], pattern: readonly string[]): boolean {
    return buffer.length >= pattern.length && pattern.every((key, i) => buffer[buffer.length - pattern.length + i] === key);
}

export function watchEggs(doc: Document, load: () => Promise<Eggs> = () => import('./eggs')): void {
    if (anyStored()) {
        void load().then((eggs) => {
            eggs.restoreEggs(doc);
        });
    }
    const buffer: string[] = [];
    doc.addEventListener('keydown', (event) => {
        if (event.ctrlKey || event.altKey || event.metaKey || event.isComposing || event.repeat) {
            return;
        }
        const target = event.target;
        if (target instanceof Element && target.closest(FIELDS) !== null) {
            buffer.length = 0;
            return;
        }
        buffer.push(event.key);
        if (buffer.length > KONAMI.length) {
            buffer.shift();
        }
        if (endsWith(buffer, KONAMI)) {
            buffer.length = 0;
            void load().then((eggs) => {
                eggs.konami(doc);
            });
            return;
        }
        if (location.pathname === '/' && endsWith(buffer, NAME)) {
            buffer.length = 0;
            void load().then((eggs) => {
                eggs.tagline(doc);
            });
        }
    });
}
