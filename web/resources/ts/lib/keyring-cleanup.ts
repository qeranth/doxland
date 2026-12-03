import { queryAll } from './dom';
import { readMe } from './islands';

export const KEYS_DB = 'doxland-keys';

export function forgetKeys(factory: IDBFactory | null = typeof indexedDB === 'object' ? indexedDB : null): void {
    try {
        factory?.deleteDatabase(KEYS_DB);
    } catch {
        return;
    }
}

export function bindKeyringCleanup(doc: Document): void {
    if (readMe() === null && doc.querySelector('[data-sign-in-step]') === null) {
        forgetKeys();
    }
    for (const form of queryAll(doc, 'form[data-clear-drafts]', HTMLFormElement)) {
        form.addEventListener('submit', (event) => {
            if (!event.defaultPrevented) {
                forgetKeys();
            }
        });
    }
}
