import { tokens } from '../motion/ease';
import { close, followers, morphing, open } from '../motion/morph';
import { popIn, popOut } from '../motion/pop';
import { read } from '../motion/rects';
import { play, reducedMotion, stop, type Motion } from '../motion/run';
import { enter, staggerDelay } from '../motion/stagger';

export type DisclosureKind = 'disclosure' | 'menu';

interface Toggle {
    readonly generation: number;
    readonly opening: boolean;
}

const MENU_OPEN_MS = 160;
const MENU_CLOSE_MS = 120;
const CONTENT_DELAY_MS = 40;
const CARET_MS = 200;
const ITEMS_OUT_MS = 100;
const CSS_POP_OUT_MS = 120;
const toggles = new WeakMap<HTMLDetailsElement, Toggle>();
const boundDocuments = new WeakSet<Document>();
let generations = 0;

function summaryOf(details: HTMLDetailsElement): HTMLElement | null {
    const summary = details.querySelector(':scope > summary');
    return summary instanceof HTMLElement ? summary : null;
}

export function panelOf(details: HTMLDetailsElement): HTMLElement | null {
    const panel = details.querySelector(':scope > ul.menu-list, :scope > .picker-list');
    return panel instanceof HTMLElement ? panel : null;
}

export function kindOf(details: HTMLDetailsElement): DisclosureKind {
    return details.matches('.menu, .picker') ? 'menu' : 'disclosure';
}

function contentOf(details: HTMLDetailsElement): HTMLElement[] {
    return Array.from(details.children).filter((child): child is HTMLElement => child instanceof HTMLElement && child.localName !== 'summary' && !child.hidden);
}

export function rowsOf(details: HTMLDetailsElement): HTMLElement[][] {
    const content = contentOf(details);
    const [only] = content;
    const source = content.length === 1 && only !== undefined && only.childElementCount > 0 ? Array.from(only.children).filter((child): child is HTMLElement => child instanceof HTMLElement && !child.hidden) : content;
    const rows: HTMLElement[][] = [];
    for (const node of source) {
        const last = rows[rows.length - 1];
        if (node.localName === 'dd' && last !== undefined && last[0]?.localName === 'dt') {
            last.push(node);
        } else {
            rows.push([node]);
        }
    }
    return rows;
}

function itemsOf(panel: HTMLElement): HTMLElement[] {
    return Array.from(panel.children).filter((child): child is HTMLElement => child instanceof HTMLElement && !child.hidden);
}

function floating(panel: HTMLElement): boolean {
    if (typeof getComputedStyle !== 'function') {
        return false;
    }
    const position = getComputedStyle(panel).position;
    return position === 'absolute' || position === 'fixed';
}

function cssPop(details: HTMLDetailsElement): boolean {
    return details.matches('.menu');
}

function turnCaret(details: HTMLDetailsElement, opened: boolean): void {
    const caret = summaryOf(details)?.querySelector('.caret');
    if (!(caret instanceof HTMLElement) || reducedMotion()) {
        return;
    }
    const all = tokens();
    play(caret, 'transform', [{ rotate: opened ? '0deg' : '180deg' }, { rotate: opened ? '180deg' : '0deg' }], { duration: CARET_MS, easing: all.navEase });
}

function staggerRows(rows: readonly HTMLElement[][], delay: number): Motion[] {
    const all = tokens();
    const items = rows.flat();
    const delays = rows.flatMap((row, index) => row.map(() => staggerDelay(index, all.stagger)));
    return [enter(items, { delay, delays })];
}

function fadeOut(nodes: readonly HTMLElement[], duration: number): Promise<boolean> {
    const all = tokens();
    return Promise.all(nodes.map((node) => play(node, 'opacity', [{ opacity: 1 }, { opacity: 0 }], { duration, easing: all.fadeEase, fill: 'forwards' }).finished)).then((done) => done.every(Boolean));
}

function release(nodes: readonly HTMLElement[]): void {
    for (const node of nodes) {
        stop(node, 'opacity');
        stop(node, 'transform');
    }
}

function closedHeight(details: HTMLDetailsElement): number {
    const summary = summaryOf(details);
    if (summary === null) {
        return 0;
    }
    const box = read(details);
    const head = read(summary);
    const style = typeof getComputedStyle === 'function' ? getComputedStyle(details) : null;
    const tail = style === null ? 0 : (Number.parseFloat(style.paddingBlockEnd) || 0) + (Number.parseFloat(style.borderBlockEndWidth) || 0);
    return Math.max(0, head.top + head.height - box.top + tail);
}

function scrollNear(panel: HTMLElement): void {
    const box = read(panel);
    const bottom = box.top + box.height - window.scrollY;
    if (bottom > innerHeight && typeof panel.scrollIntoView === 'function') {
        panel.scrollIntoView({ block: 'nearest', inline: 'nearest', behavior: reducedMotion() ? 'auto' : 'smooth' });
    }
}

export function disclosureState(details: HTMLDetailsElement): 'opening' | 'closing' | 'open' | 'closed' {
    const toggle = toggles.get(details);
    if (toggle !== undefined) {
        return toggle.opening ? 'opening' : 'closing';
    }
    return details.open ? 'open' : 'closed';
}

function expanded(details: HTMLDetailsElement, on: boolean): void {
    const summary = summaryOf(details);
    if (summary?.hasAttribute('aria-expanded') === true) {
        summary.setAttribute('aria-expanded', on ? 'true' : 'false');
    }
}

export async function openDisclosure(details: HTMLDetailsElement): Promise<boolean> {
    const state = disclosureState(details);
    if (state === 'open' || state === 'opening') {
        return true;
    }
    expanded(details, true);
    const generation = ++generations;
    toggles.set(details, { generation, opening: true });
    const all = tokens();
    const finish = (done: boolean): boolean => {
        if (toggles.get(details)?.generation === generation) {
            toggles.delete(details);
        }
        return done;
    };
    if (kindOf(details) === 'menu') {
        const panel = panelOf(details);
        if (panel === null) {
            details.open = true;
            return finish(true);
        }
        const items = itemsOf(panel);
        release(items);
        if (reducedMotion()) {
            details.open = true;
            scrollNear(panel);
            return finish(true);
        }
        if (details.open && morphing(panel) === null) {
            staggerRows(
                items.map((item) => [item]),
                0,
            );
            return finish(true);
        }
        if (morphing(panel) !== null || !floating(panel)) {
            const holder: { items: Promise<unknown> } = { items: Promise.resolve() };
            const morph = open(panel, {
                duration: MENU_OPEN_MS,
                easing: all.navEase,
                followers: followers(panel),
                change: () => {
                    details.open = true;
                    holder.items = Promise.all(
                        staggerRows(
                            items.map((item) => [item]),
                            0,
                        ).map((motion) => motion.finished),
                    );
                },
                hold: new Promise((resolve) => {
                    queueMicrotask(() => {
                        resolve(holder.items);
                    });
                }),
            });
            scrollNear(panel);
            return finish(await morph);
        }
        details.open = true;
        read(panel);
        const motions = staggerRows(
            items.map((item) => [item]),
            0,
        );
        if (!cssPop(details)) {
            motions.push(popIn(panel, summaryOf(details)));
        }
        scrollNear(panel);
        const done = await Promise.all(motions.map((motion) => motion.finished));
        return finish(done.every(Boolean));
    }
    const rows = rowsOf(details);
    const flat = rows.flat();
    release(flat);
    if (reducedMotion()) {
        details.open = true;
        for (const node of contentOf(details)) {
            play(node, 'opacity', [{ opacity: 0 }, { opacity: 1 }], { duration: all.reduced, easing: all.fadeEase });
        }
        return finish(true);
    }
    if (details.open && morphing(details) === null) {
        turnCaret(details, true);
        for (const node of contentOf(details)) {
            play(node, 'opacity', [{ opacity: 0 }, { opacity: 1 }], { duration: all.in, easing: all.fadeEase });
        }
        return finish(true);
    }
    const from = details.open ? closedHeight(details) : read(details).height;
    turnCaret(details, true);
    const holder: { rows: Promise<unknown> } = { rows: Promise.resolve() };
    const morph = open(details, {
        from,
        change: () => {
            details.open = true;
            holder.rows = Promise.all(staggerRows(rowsOf(details), CONTENT_DELAY_MS).map((motion) => motion.finished));
        },
        hold: new Promise((resolve) => {
            queueMicrotask(() => {
                resolve(holder.rows);
            });
        }),
    });
    return finish(await morph);
}

export async function closeDisclosure(details: HTMLDetailsElement, after: () => void = () => undefined): Promise<boolean> {
    const state = disclosureState(details);
    if (state === 'closed' || state === 'closing') {
        after();
        return true;
    }
    expanded(details, false);
    const generation = ++generations;
    toggles.set(details, { generation, opening: false });
    const all = tokens();
    const current = (): boolean => toggles.get(details)?.generation === generation;
    const finish = (done: boolean): boolean => {
        if (current()) {
            toggles.delete(details);
            after();
        }
        return done;
    };
    if (kindOf(details) === 'menu') {
        const panel = panelOf(details);
        const items = panel === null ? [] : itemsOf(panel);
        if (panel === null || reducedMotion()) {
            details.open = false;
            release(items);
            return finish(true);
        }
        const inFlow = !floating(panel) || morphing(panel) !== null;
        const faded = await fadeOut(items, ITEMS_OUT_MS);
        if (!current()) {
            return false;
        }
        if (inFlow) {
            const done = await close(panel, {
                duration: MENU_CLOSE_MS,
                easing: all.fadeEase,
                change: () => {
                    details.open = false;
                    release(items);
                },
            });
            return finish(done && faded);
        }
        if (cssPop(details)) {
            details.open = false;
            setTimeout(() => {
                if (!details.open) {
                    release(items);
                }
            }, CSS_POP_OUT_MS);
            return finish(faded);
        }
        const out = await popOut(panel, summaryOf(details)).finished;
        if (current()) {
            details.open = false;
            release([panel, ...items]);
        }
        return finish(out && faded);
    }
    const content = contentOf(details);
    if (reducedMotion()) {
        await fadeOut(content, all.reduced);
        if (current()) {
            details.open = false;
            release([...content, ...rowsOf(details).flat()]);
        }
        return finish(true);
    }
    const target = closedHeight(details);
    const rows = rowsOf(details).flat();
    release(rows);
    const faded = await fadeOut(content, all.out);
    if (!current()) {
        return false;
    }
    turnCaret(details, false);
    const done = await close(details, {
        to: target,
        change: () => {
            details.open = false;
            release(content);
        },
    });
    return finish(done && faded);
}

export function toggleDisclosure(details: HTMLDetailsElement): Promise<boolean> {
    const state = disclosureState(details);
    return state === 'open' || state === 'opening' ? closeDisclosure(details) : openDisclosure(details);
}

function animated(details: HTMLDetailsElement): boolean {
    return !details.hasAttribute('data-static') && details.closest('[data-static]') === null;
}

export function bindDisclosures(doc: Document): void {
    if (boundDocuments.has(doc)) {
        return;
    }
    boundDocuments.add(doc);
    doc.addEventListener('click', (event) => {
        if (event.defaultPrevented || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) {
            return;
        }
        const target = event.target;
        const summary = target instanceof Element ? target.closest('summary') : null;
        const details = summary?.parentElement;
        if (summary === null || summary === undefined || !(details instanceof HTMLDetailsElement) || summaryOf(details) !== summary || !animated(details)) {
            return;
        }
        if (target instanceof Element && target !== summary && target.closest('a[href], button, input, select, textarea, label') !== null && summary.contains(target.closest('a[href], button, input, select, textarea, label'))) {
            return;
        }
        event.preventDefault();
        void toggleDisclosure(details);
    }, { capture: true });
}
