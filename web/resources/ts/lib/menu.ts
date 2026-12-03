import { closeDisclosure, disclosureState, openDisclosure } from './disclose';
import { queryAll } from './dom';

const MENU = 'details.menu';
const ITEMS = ':scope > ul.menu-list a[href], :scope > ul.menu-list button:not([disabled])';
const WIDE = '(min-width: 600px)';
const boundMenus = new WeakSet<HTMLDetailsElement>();
const boundDocuments = new WeakSet<Document>();

function summaryOf(menu: HTMLDetailsElement): HTMLElement | null {
    const summary = menu.querySelector(':scope > summary');
    return summary instanceof HTMLElement ? summary : null;
}

export function menuItems(menu: HTMLDetailsElement): HTMLElement[] {
    return queryAll(menu, ITEMS, HTMLElement).filter((item) => !item.hidden && item.closest('[hidden]') === null);
}

function wide(): boolean {
    return typeof matchMedia === 'function' && matchMedia(WIDE).matches;
}

function place(menu: HTMLDetailsElement): void {
    menu.classList.remove('menu-up', 'menu-start');
    const list = menu.querySelector(':scope > ul.menu-list');
    const summary = summaryOf(menu);
    if (!(list instanceof HTMLElement) || summary === null) {
        return;
    }
    if (wide()) {
        const box = list.getBoundingClientRect();
        const anchor = summary.getBoundingClientRect();
        if (box.bottom > innerHeight && anchor.top - box.height >= 0) {
            menu.classList.add('menu-up');
        }
        if (box.left < 0 || box.right > (document.documentElement.clientWidth || innerWidth)) {
            menu.classList.add('menu-start');
        }
    }
}

export function closeMenu(menu: HTMLDetailsElement, returnFocus: boolean): void {
    const state = disclosureState(menu);
    if (state === 'closed' || state === 'closing') {
        return;
    }
    summaryOf(menu)?.setAttribute('aria-expanded', 'false');
    if (returnFocus) {
        summaryOf(menu)?.focus();
    }
    void closeDisclosure(menu);
}

export function openMenus(doc: Document): HTMLDetailsElement[] {
    return queryAll(doc, `${MENU}[open]`, HTMLDetailsElement).filter((menu) => disclosureState(menu) !== 'closing');
}

export function openMenu(menu: HTMLDetailsElement): void {
    summaryOf(menu)?.setAttribute('aria-expanded', 'true');
    void openDisclosure(menu);
    place(menu);
    menuItems(menu)[0]?.focus();
}

function move(menu: HTMLDetailsElement, key: string): boolean {
    const items = menuItems(menu);
    if (items.length === 0) {
        return false;
    }
    const active = document.activeElement;
    const index = items.findIndex((item) => item === active);
    let next: number;
    switch (key) {
        case 'ArrowDown':
            next = index === -1 ? 0 : (index + 1) % items.length;
            break;
        case 'ArrowUp':
            next = index === -1 ? items.length - 1 : (index - 1 + items.length) % items.length;
            break;
        case 'Home':
            next = 0;
            break;
        case 'End':
            next = items.length - 1;
            break;
        default:
            return false;
    }
    items[next]?.focus();
    return true;
}

function bindMenu(menu: HTMLDetailsElement): void {
    const summary = summaryOf(menu);
    if (summary === null || boundMenus.has(menu)) {
        return;
    }
    boundMenus.add(menu);
    summary.setAttribute('aria-haspopup', 'true');
    summary.setAttribute('aria-expanded', menu.open ? 'true' : 'false');
    menu.addEventListener('toggle', () => {
        const opened = menu.open && disclosureState(menu) !== 'closing';
        summary.setAttribute('aria-expanded', opened ? 'true' : 'false');
        if (!opened) {
            return;
        }
        for (const other of openMenus(menu.ownerDocument)) {
            if (other !== menu && !other.contains(menu)) {
                closeMenu(other, false);
            }
        }
        place(menu);
    });
    menu.addEventListener('keydown', (event) => {
        if (event.altKey || event.ctrlKey || event.metaKey) {
            return;
        }
        if (event.key === 'Escape' && menu.open) {
            event.preventDefault();
            event.stopPropagation();
            closeMenu(menu, true);
            return;
        }
        if (!menu.open) {
            if (event.key === 'ArrowDown' && event.target === summary) {
                event.preventDefault();
                openMenu(menu);
            }
            return;
        }
        if (move(menu, event.key)) {
            event.preventDefault();
        }
    });
    menu.addEventListener('focusout', (event) => {
        const next = event.relatedTarget;
        if (menu.open && next instanceof Node && !menu.contains(next)) {
            closeMenu(menu, false);
        }
    });
}

export function bindMenus(doc: Document): void {
    for (const menu of queryAll(doc, MENU, HTMLDetailsElement)) {
        bindMenu(menu);
    }
    if (boundDocuments.has(doc)) {
        return;
    }
    boundDocuments.add(doc);
    doc.addEventListener('click', (event) => {
        const target = event.target;
        for (const menu of openMenus(doc)) {
            if (!(target instanceof Node) || !menu.contains(target)) {
                closeMenu(menu, false);
            }
        }
    });
    addEventListener('resize', () => {
        for (const menu of openMenus(doc)) {
            place(menu);
        }
    });
}
