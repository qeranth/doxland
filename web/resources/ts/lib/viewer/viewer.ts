import { tokens } from '../../motion/ease';
import { gestures, type DragState, type PinchState } from '../../motion/gesture';
import { swapLabel } from '../../motion/label';
import type { Box } from '../../motion/rects';
import { combine, play, reducedMotion, stop, stopAll, type Motion } from '../../motion/run';
import { IDENTITY, tileFrame, zoomIn, zoomOut, type Placement } from '../../motion/zoom';
import { clipboardAvailable, copyFeedback } from '../clipboard';
import { el, localImage, setLocalUrl } from '../dom';
import { t } from '../i18n';
import { overlayEntry, readEntry, withOverlay } from '../../nav/history';
import { asciiColumns, clampZoom, DOUBLE_TAP_MS, DOUBLE_TAP_SCALE, inViewport, maxZoom, NO_ZOOM, pullCloses, pullDim, pullScale, settleDuration, sheetLeaves, slideOffset, swipeDistance, swipeOutcome, zoomAround, zoomTransform, type Zoom } from './model';

export interface LoadedImage {
    readonly url: string;
    readonly release: () => void;
}

export interface ViewerItem {
    readonly alt: string;
    readonly width: number;
    readonly height: number;
    readonly type: string;
    readonly reportUrl: string | null;
    readonly protectedPhoto: boolean;
    readonly tile: HTMLElement | null;
    preview(): string | null;
    load(): Promise<LoadedImage>;
    ascii(cols: number): Promise<string>;
    download(): Promise<void>;
}

export interface ViewerHooks {
    readonly makePaste: (art: string, protectedPhoto: boolean) => void;
    readonly navigate: (url: string) => void;
}

type Mode = 'closed' | 'opening' | 'open' | 'closing';
type Drag = 'swipe' | 'pull' | 'pan' | null;

interface Slide {
    readonly node: HTMLElement;
    index: number;
    image: HTMLImageElement | null;
    upgraded: boolean;
}

const OPENING_HINT_MS = 150;
const CHROME_MS = 160;
const CHROME_DELAY_MS = 80;
const UPGRADE_MS = 120;
const DOUBLE_ZOOM_MS = 240;
const RETURN_MS = 200;
const SHEET_DIM = 0.4;
const PREVIEW_WAIT_MS = 120;

function viewportBox(node: Element): Box {
    const rect = node.getBoundingClientRect();
    return { left: rect.left, top: rect.top, width: rect.width, height: rect.height };
}

function bracketedLabel(label: string): HTMLSpanElement[] {
    return [el('span', { className: 'bk', text: '[ ', attrs: { 'aria-hidden': 'true' } }), el('span', { text: label }), el('span', { className: 'bk', text: ' ]', attrs: { 'aria-hidden': 'true' } })];
}

function action(name: string, label: string): HTMLButtonElement {
    return el('button', { className: 'vw-act', attrs: { type: 'button', 'data-act': name } }, bracketedLabel(label));
}

async function decoded(image: HTMLImageElement, wait: number): Promise<void> {
    if (typeof image.decode !== 'function') {
        return;
    }
    await Promise.race([image.decode().catch(() => undefined), new Promise((resolve) => setTimeout(resolve, wait))]);
}

export class Viewer {
    readonly dialog: HTMLDialogElement;
    private readonly dim: HTMLDivElement;
    private readonly stage: HTMLDivElement;
    private readonly track: HTMLDivElement;
    private readonly slides: [Slide, Slide, Slide];
    private readonly count: HTMLParagraphElement;
    private readonly countText: HTMLElement;
    private readonly caption: HTMLParagraphElement;
    private readonly bar: HTMLDivElement;
    private readonly closeButton: HTMLButtonElement;
    private readonly downloadButton: HTMLButtonElement;
    private readonly asciiButton: HTMLButtonElement;
    private readonly reportLink: HTMLAnchorElement;
    private readonly infoButton: HTMLButtonElement;
    private readonly prevButton: HTMLButtonElement;
    private readonly nextButton: HTMLButtonElement;
    private readonly sheet: HTMLElement;
    private readonly sheetDesc: HTMLParagraphElement;
    private readonly sheetPos: HTMLParagraphElement;
    private readonly sheetSize: HTMLParagraphElement;
    private readonly sheetProtected: HTMLParagraphElement;
    private readonly sheetAscii: HTMLParagraphElement;
    private readonly status: HTMLParagraphElement;
    private items: readonly ViewerItem[] = [];
    private index = 0;
    private mode: Mode = 'closed';
    private zoom: Zoom = NO_ZOOM;
    private drag: Drag = null;
    private chromeShown = true;
    private asciiArt: string | null = null;
    private sheetOpen = false;
    private stageBox: Box = { left: 0, top: 0, width: 0, height: 0 };
    private imageBox: Box = { left: 0, top: 0, width: 0, height: 0 };
    private tapTimer: ReturnType<typeof setTimeout> | null = null;
    private hintTimer: ReturnType<typeof setTimeout> | null = null;
    private pinchStart: Zoom = NO_ZOOM;
    private readonly loaded = new Map<number, LoadedImage>();
    private readonly pending = new Map<number, Promise<LoadedImage | null>>();
    private generation = 0;
    private historyPushed = false;
    private trackMotion: Motion | null = null;

    constructor(
        private readonly doc: Document,
        private hooks: ViewerHooks,
    ) {
        this.dim = el('div', { className: 'vw-dim', attrs: { 'aria-hidden': 'true' } });
        this.track = el('div', { className: 'vw-track' });
        const slide = (slot: string): Slide => ({ node: el('figure', { className: 'vw-slide', attrs: { 'data-slot': slot } }), index: -1, image: null, upgraded: false });
        this.slides = [slide('prev'), slide('current'), slide('next')];
        for (const item of this.slides) {
            const style = item.node.style;
            style.setProperty('position', 'absolute');
            style.setProperty('inset', '0');
            this.track.append(item.node);
        }
        this.stage = el('div', { className: 'vw-stage' }, [this.track]);
        this.countText = el('bdi', { attrs: { dir: 'ltr' } });
        this.count = el('p', { className: 'vw-count', attrs: { 'aria-hidden': 'true' } }, [this.countText]);
        this.caption = el('p', { className: 'vw-caption', attrs: { dir: 'auto' } });
        this.closeButton = action('close', t('lightboxClose'));
        this.downloadButton = action('download', t('lightboxDownload'));
        this.asciiButton = el('button', { className: 'vw-act', attrs: { type: 'button', 'data-act': 'ascii' } }, [
            el('span', { className: 'w-set' }, [el('span', { attrs: { 'data-label': 'ascii' } }, bracketedLabel(t('lightboxAscii'))), el('span', { attrs: { 'data-label': 'photo', 'aria-hidden': 'true' } }, bracketedLabel(t('lightboxPhoto')))]),
        ]);
        this.reportLink = el('a', { className: 'vw-act', attrs: { 'data-act': 'report' } }, bracketedLabel(t('lightboxReport')));
        this.infoButton = action('info', t('lightboxInfo'));
        this.infoButton.setAttribute('aria-expanded', 'false');
        this.bar = el('div', { className: 'vw-bar' }, [this.closeButton, this.downloadButton, this.asciiButton, this.reportLink, this.infoButton]);
        this.prevButton = el('button', { className: 'vw-side', text: '[ <- ]', attrs: { type: 'button', 'data-side': 'prev', 'aria-label': t('lightboxPrev') } });
        this.nextButton = el('button', { className: 'vw-side', text: '[ -> ]', attrs: { type: 'button', 'data-side': 'next', 'aria-label': t('lightboxNext') } });
        this.sheetDesc = el('p', { className: 'vw-desc', attrs: { dir: 'auto' } });
        this.sheetPos = el('p', { className: 'vw-pos' });
        this.sheetSize = el('p', { className: 'vw-size' });
        this.sheetProtected = el('p', { className: 'vw-protected', text: t('photosInfoProtected') });
        this.sheetAscii = el('p', { className: 'vw-ascii-acts' });
        this.sheet = el('section', { className: 'vw-sheet', attrs: { 'aria-label': t('lightboxInfo') } }, [el('div', { className: 'vw-grip', attrs: { 'aria-hidden': 'true' } }), this.sheetDesc, this.sheetPos, this.sheetSize, this.sheetProtected, this.sheetAscii]);
        this.sheet.hidden = true;
        this.status = el('p', { className: 'sr-only', attrs: { role: 'status', 'aria-live': 'polite' } });
        this.dialog = el('dialog', { className: 'viewer', attrs: { 'aria-label': t('lightboxLabel') } }, [this.dim, this.stage, this.count, this.caption, this.bar, this.prevButton, this.nextButton, this.sheet, this.status]);
        this.bind();
    }

    isOpen(): boolean {
        return this.mode !== 'closed';
    }

    use(hooks: ViewerHooks): void {
        this.hooks = hooks;
    }

    private gone(): boolean {
        return this.mode === 'closed' || this.mode === 'closing';
    }

    private rtl(): boolean {
        return this.doc.documentElement.dir === 'rtl';
    }

    private current(): ViewerItem | null {
        return this.items[this.index] ?? null;
    }

    private bind(): void {
        this.closeButton.addEventListener('click', () => {
            void this.close('zoom');
        });
        this.downloadButton.addEventListener('click', () => {
            void this.current()?.download();
        });
        this.asciiButton.addEventListener('click', () => {
            void this.toggleAscii();
        });
        this.infoButton.addEventListener('click', () => {
            if (this.sheetOpen) {
                this.closeSheet();
            } else {
                this.openSheet();
            }
        });
        this.caption.addEventListener('click', () => {
            this.openSheet();
        });
        this.reportLink.addEventListener('click', (event) => {
            const url = this.current()?.reportUrl ?? null;
            if (url === null || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) {
                return;
            }
            event.preventDefault();
            void this.close('fade').then(() => {
                this.hooks.navigate(url);
            });
        });
        this.prevButton.addEventListener('click', () => {
            this.step(-1);
        });
        this.nextButton.addEventListener('click', () => {
            this.step(1);
        });
        this.dialog.addEventListener('cancel', (event) => {
            event.preventDefault();
            if (this.sheetOpen) {
                this.closeSheet();
                return;
            }
            void this.close('zoom');
        });
        this.dialog.addEventListener('keydown', (event) => {
            this.key(event);
        });
        this.stage.addEventListener(
            'wheel',
            (event) => {
                if (!event.ctrlKey || this.asciiArt !== null || this.mode !== 'open') {
                    return;
                }
                event.preventDefault();
                this.zoomTo(zoomAround(this.zoom, this.imageBox, event.clientX, event.clientY, this.zoom.scale * (event.deltaY < 0 ? 1.25 : 0.8)), 0);
            },
            { passive: false },
        );
        gestures(this.stage, {
            accept: () => this.mode === 'open' && !this.sheetOpen,
            dragStart: (state) => {
                this.dragStart(state);
            },
            dragMove: (state) => {
                this.dragMove(state);
            },
            dragEnd: (state, cancelled) => {
                this.dragEnd(state, cancelled);
            },
            pinchStart: () => {
                this.pinchStart = this.zoom;
                this.drag = null;
            },
            pinchMove: (state) => {
                this.pinchMove(state);
            },
            pinchEnd: () => {
                this.pinchEnd();
            },
            tap: (x, y) => {
                this.tap(x, y);
            },
        });
        this.stage.addEventListener('pointerdown', () => {
            if (this.sheetOpen) {
                this.closeSheet();
            }
        });
        gestures(this.sheet, {
            accept: () => this.sheetOpen && this.sheet.scrollTop <= 0,
            dragMove: (state) => {
                if (state.axis === 'y') {
                    const dy = Math.max(0, state.dy);
                    this.sheet.style.setProperty('translate', `0px ${String(dy)}px`);
                    this.sheet.style.setProperty('clip-path', `inset(0px 0px ${String(dy)}px 0px)`);
                }
            },
            dragEnd: (state) => {
                const height = this.sheet.getBoundingClientRect().height;
                if (state.axis === 'y' && sheetLeaves(state.dy, state.vy, height)) {
                    this.closeSheet(Math.max(0, state.dy));
                    return;
                }
                const all = tokens();
                const from = Math.max(0, state.dy);
                this.sheet.style.removeProperty('translate');
                this.sheet.style.removeProperty('clip-path');
                play(this.sheet, 'transform', [{ translate: `0px ${String(from)}px` }, { translate: '0px 0px' }], { duration: RETURN_MS, easing: all.navEase });
                play(this.sheet, 'clip', [{ clipPath: `inset(0px 0px ${String(from)}px 0px)` }, { clipPath: 'inset(0px 0px 0px 0px)' }], { duration: RETURN_MS, easing: all.navEase });
            },
        });
        addEventListener('popstate', () => {
            if (this.mode !== 'closed' && this.historyPushed && !overlayEntry(history.state)) {
                this.historyPushed = false;
                void this.close('zoom');
            }
        });
        addEventListener('resize', () => {
            if (this.mode === 'open') {
                this.measure();
                this.layoutSlides(0);
                this.applyZoom(clampZoom(this.zoom, this.imageBox, this.stageBox, this.maxScale()));
            }
        });
        this.doc.addEventListener('doxland:leaving', () => {
            if (this.mode !== 'closed') {
                this.historyPushed = false;
                void this.close('fade');
            }
        });
    }

    open(items: readonly ViewerItem[], index: number): void {
        if (items.length === 0 || this.mode !== 'closed') {
            return;
        }
        this.generation += 1;
        this.items = items;
        this.index = Math.min(Math.max(0, index), items.length - 1);
        this.zoom = NO_ZOOM;
        this.drag = null;
        this.asciiArt = null;
        this.chromeShown = true;
        this.mode = 'opening';
        if (!this.dialog.isConnected) {
            this.doc.body.append(this.dialog);
        }
        swapLabel(this.asciiButton, 'ascii');
        this.dialog.style.setProperty('opacity', '0');
        this.dialog.showModal();
        this.pushHistory();
        void this.reveal(this.generation);
    }

    private pushHistory(): void {
        const entry = readEntry(history.state);
        if (entry === null || overlayEntry(history.state)) {
            this.historyPushed = false;
            return;
        }
        history.pushState(withOverlay(entry), '', location.href);
        this.historyPushed = true;
    }

    private async reveal(generation: number): Promise<void> {
        const all = tokens();
        const item = this.current();
        if (item === null) {
            return;
        }
        const tile = item.tile;
        const tileBox = tile === null ? null : viewportBox(tile);
        this.measure();
        this.layoutSlides(0);
        this.fillSlides();
        this.updateChrome();
        const slide = this.slides[1];
        const image = slide.image;
        if (image !== null) {
            await decoded(image, PREVIEW_WAIT_MS);
        }
        if (generation !== this.generation) {
            return;
        }
        this.imageBox = image === null ? this.stageBox : viewportBox(image);
        const reduced = reducedMotion();
        const visible = tileBox !== null && inViewport(tileBox, { width: innerWidth, height: innerHeight });
        const motions: Motion[] = [];
        motions.push(play(this.dim, 'opacity', [{ opacity: 0 }, { opacity: 1 }], { duration: reduced ? all.reduced : all.zoom, easing: reduced ? all.fadeEase : all.navEase }));
        this.dialog.style.removeProperty('opacity');
        if (image !== null && visible && tileBox !== null && !reduced) {
            const fit = tile?.closest('.ph-n1') !== null ? 'contain' : 'cover';
            const frame = tileFrame(this.imageBox, tileBox, fit);
            this.hideTile(tile, true);
            motions.push(zoomIn(image, frame.placement, frame.crop));
        } else if (image !== null) {
            motions.push(play(image, 'opacity', [{ opacity: 0 }, { opacity: 1 }], { duration: reduced ? all.reduced : all.popIn, easing: all.fadeEase }));
        }
        for (const part of [this.bar, this.count, this.caption]) {
            if (part.getClientRects().length > 0) {
                motions.push(play(part, 'opacity', [{ opacity: 0 }, { opacity: 1 }], { duration: CHROME_MS, delay: reduced ? 0 : CHROME_DELAY_MS, easing: all.fadeEase, fill: 'backwards' }));
            }
        }
        this.closeButton.focus({ preventScroll: true });
        this.announce();
        const done = await combine(motions).finished;
        if (generation !== this.generation) {
            return;
        }
        this.hideTile(tile, false);
        if (image !== null) {
            stopAll(image);
            image.style.removeProperty('transform-origin');
        }
        this.mode = 'open';
        if (!done) {
            this.imageBox = image === null ? this.stageBox : viewportBox(image);
        }
        void this.upgrade(this.index);
        this.preloadNeighbours();
    }

    private hideTile(tile: HTMLElement | null, hidden: boolean): void {
        if (tile === null) {
            return;
        }
        if (hidden) {
            tile.style.setProperty('opacity', '0');
        } else {
            tile.style.removeProperty('opacity');
        }
    }

    private measure(): void {
        this.stageBox = viewportBox(this.stage);
        const image = this.slides[1].image;
        if (image !== null && image.isConnected) {
            const previous = this.zoom;
            image.style.removeProperty('transform');
            this.imageBox = viewportBox(image);
            this.applyZoom(previous);
        }
    }

    private layoutSlides(dx: number): void {
        const width = this.stageBox.width || innerWidth;
        const rtl = this.rtl();
        this.slides.forEach((slide, position) => {
            const slot = (position - 1) as -1 | 0 | 1;
            slide.node.style.setProperty('transform', `translateX(${String(slideOffset(slot, width, rtl))}px)`);
        });
        this.track.style.setProperty('transform', `translateX(${String(dx)}px)`);
    }

    private fillSlide(slide: Slide, index: number): void {
        const item = this.items[index];
        if (slide.index === index && (slide.image !== null || item === undefined)) {
            return;
        }
        slide.index = index;
        slide.upgraded = false;
        slide.image = null;
        if (item === undefined) {
            slide.node.replaceChildren();
            return;
        }
        const url = this.loaded.get(index)?.url ?? item.preview();
        if (url === null) {
            slide.node.replaceChildren(el('p', { className: 'vw-unreadable', text: t('lightboxOpening') }));
            return;
        }
        const image = this.makeImage(item, url);
        slide.image = image;
        slide.upgraded = this.loaded.has(index);
        slide.node.replaceChildren(image);
    }

    private makeImage(item: ViewerItem, url: string): HTMLImageElement {
        const image = localImage(url, { className: 'vw-img', attrs: { alt: this.altOf(item), width: String(item.width), height: String(item.height), draggable: 'false', decoding: 'async' } });
        image.style.setProperty('grid-area', '1 / 1');
        return image;
    }

    private altOf(item: ViewerItem): string {
        return item.alt === '' ? t('lightboxPositionSpoken', { n: this.items.indexOf(item) + 1, count: this.items.length }) : item.alt;
    }

    private fillSlides(): void {
        this.fillSlide(this.slides[0], this.index - 1);
        this.fillSlide(this.slides[1], this.index);
        this.fillSlide(this.slides[2], this.index + 1);
    }

    private updateChrome(): void {
        const item = this.current();
        if (item === null) {
            return;
        }
        this.countText.textContent = t('lightboxPosition', { n: this.index + 1, count: this.items.length });
        this.count.hidden = this.items.length < 2;
        this.caption.textContent = item.alt;
        this.prevButton.hidden = this.items.length < 2;
        this.nextButton.hidden = this.items.length < 2;
        this.prevButton.disabled = this.index === 0;
        this.nextButton.disabled = this.index === this.items.length - 1;
        this.reportLink.hidden = item.reportUrl === null;
        if (item.reportUrl === null) {
            this.reportLink.removeAttribute('href');
        } else {
            setLocalUrl(this.reportLink, item.reportUrl);
        }
        this.downloadButton.disabled = this.slides[1].image === null;
        this.sheetDesc.textContent = item.alt === '' ? t('photosNoDescription') : item.alt;
        this.sheetPos.textContent = t('lightboxPositionSpoken', { n: this.index + 1, count: this.items.length });
        const size = t('photosInfoSize', { width: item.width, height: item.height, type: item.type });
        this.sheetSize.textContent = item.type === '' ? size.replace(/\s*·\s*$/u, '') : size;
        this.sheetSize.hidden = item.width <= 0 || item.height <= 0;
        this.sheetProtected.hidden = !item.protectedPhoto;
        this.renderAsciiActions();
    }

    private announce(): void {
        const item = this.current();
        if (item === null) {
            return;
        }
        const position = t('lightboxPositionSpoken', { n: this.index + 1, count: this.items.length });
        this.status.textContent = item.alt === '' ? position : `${position}. ${item.alt}`;
    }

    private request(index: number): Promise<LoadedImage | null> {
        const known = this.loaded.get(index);
        if (known !== undefined) {
            return Promise.resolve(known);
        }
        const running = this.pending.get(index);
        if (running !== undefined) {
            return running;
        }
        const item = this.items[index];
        if (item === undefined) {
            return Promise.resolve(null);
        }
        const work = item.load().then(
            (loaded) => {
                this.loaded.set(index, loaded);
                this.pending.delete(index);
                return loaded;
            },
            () => {
                this.pending.delete(index);
                return null;
            },
        );
        this.pending.set(index, work);
        return work;
    }

    private async upgrade(index: number): Promise<void> {
        const generation = this.generation;
        const slide = this.slides.find((candidate) => candidate.index === index);
        if (slide === undefined || slide.upgraded) {
            return;
        }
        if (this.hintTimer !== null) {
            clearTimeout(this.hintTimer);
        }
        this.hintTimer = setTimeout(() => {
            this.hintTimer = null;
            if (this.index === index && !slide.upgraded) {
                this.status.textContent = t('lightboxOpening');
            }
        }, OPENING_HINT_MS);
        const loaded = await this.request(index);
        if (generation !== this.generation || slide.index !== index || slide.upgraded || this.mode === 'closed') {
            return;
        }
        const item = this.items[index];
        if (loaded === null || item === undefined) {
            if (slide.image === null) {
                slide.node.replaceChildren(el('p', { className: 'vw-unreadable', text: t('photosUnreadable') }));
                if (index === this.index) {
                    this.downloadButton.disabled = true;
                    this.status.textContent = t('photosUnreadable');
                }
            }
            return;
        }
        const image = this.makeImage(item, loaded.url);
        await decoded(image, 4000);
        if (generation !== this.generation || slide.index !== index || slide.upgraded) {
            return;
        }
        const old = slide.image;
        slide.upgraded = true;
        slide.image = image;
        if (index === this.index && this.zoom.scale !== 1) {
            image.style.setProperty('transform-origin', '0 0');
            image.style.setProperty('transform', zoomTransform(this.zoom));
        }
        if (old === null || reducedMotion()) {
            slide.node.replaceChildren(image);
        } else {
            slide.node.append(image);
            const all = tokens();
            void play(image, 'opacity', [{ opacity: 0 }, { opacity: 1 }], { duration: UPGRADE_MS, easing: all.fadeEase }).finished.then(() => {
                old.remove();
            });
        }
        if (index === this.index) {
            this.downloadButton.disabled = false;
            this.announce();
        }
    }

    private preloadNeighbours(): void {
        for (const index of [this.index + 1, this.index - 1]) {
            if (index >= 0 && index < this.items.length) {
                void this.request(index).then((loaded) => {
                    if (loaded !== null) {
                        void this.upgrade(index);
                    }
                });
            }
        }
    }

    private maxScale(): number {
        const item = this.current();
        return maxZoom(item?.width ?? 0, this.imageBox.width);
    }

    private applyZoom(zoom: Zoom): void {
        this.zoom = zoom;
        const image = this.slides[1].image;
        if (image === null) {
            return;
        }
        if (zoom.scale === 1 && zoom.x === 0 && zoom.y === 0) {
            image.style.removeProperty('transform');
            image.style.removeProperty('transform-origin');
            return;
        }
        image.style.setProperty('transform-origin', '0 0');
        image.style.setProperty('transform', zoomTransform(zoom));
    }

    private zoomTo(target: Zoom, duration: number): void {
        const clamped = clampZoom(target, this.imageBox, this.stageBox, this.maxScale());
        const image = this.slides[1].image;
        const from = this.zoom;
        this.applyZoom(clamped);
        if (image === null || duration <= 0 || reducedMotion()) {
            return;
        }
        const all = tokens();
        image.style.setProperty('transform-origin', '0 0');
        play(image, 'transform', [{ transform: zoomTransform(from) }, { transform: zoomTransform(clamped) }], { duration, easing: all.navEase });
    }

    private tap(x: number, y: number): void {
        if (this.tapTimer !== null) {
            clearTimeout(this.tapTimer);
            this.tapTimer = null;
            if (this.asciiArt === null) {
                const target = this.zoom.scale > 1 ? NO_ZOOM : zoomAround(NO_ZOOM, this.imageBox, x, y, DOUBLE_TAP_SCALE);
                this.zoomTo(target, DOUBLE_ZOOM_MS);
            }
            return;
        }
        this.tapTimer = setTimeout(() => {
            this.tapTimer = null;
            this.toggleChrome();
        }, DOUBLE_TAP_MS);
    }

    private toggleChrome(): void {
        const all = tokens();
        this.chromeShown = !this.chromeShown;
        const from = this.chromeShown ? 0 : 1;
        const to = this.chromeShown ? 1 : 0;
        for (const part of this.chromeParts()) {
            part.style.setProperty('opacity', String(to));
            part.inert = !this.chromeShown;
            play(part, 'opacity', [{ opacity: from }, { opacity: to }], { duration: CHROME_MS, easing: all.fadeEase });
        }
    }

    private dragStart(state: DragState): void {
        stop(this.track, 'transform');
        if (this.zoom.scale > 1) {
            this.drag = 'pan';
            this.pinchStart = this.zoom;
            return;
        }
        if (state.axis === 'x' && this.items.length > 0) {
            this.drag = 'swipe';
            this.trackMotion?.cancel();
            return;
        }
        this.drag = state.axis === 'y' && state.dy > 0 ? 'pull' : null;
        if (this.drag === 'pull') {
            const image = this.slides[1].image;
            image?.style.setProperty('transform-origin', '50% 50%');
            image?.style.setProperty('will-change', 'transform');
            this.hideTile(this.current()?.tile ?? null, true);
        }
    }

    private chromeParts(): HTMLElement[] {
        return [this.bar, this.count, this.caption, this.prevButton, this.nextButton];
    }

    private chromeOpacity(part: HTMLElement): number {
        const inline = part.style.getPropertyValue('opacity');
        return inline === '' ? (this.chromeShown ? 1 : 0) : Number(inline);
    }

    private dragMove(state: DragState): void {
        if (this.drag === 'pan') {
            this.applyZoom(clampZoom({ scale: this.pinchStart.scale, x: this.pinchStart.x + state.dx, y: this.pinchStart.y + state.dy }, this.imageBox, this.stageBox, this.maxScale()));
            return;
        }
        if (this.drag === 'swipe') {
            this.track.style.setProperty('transform', `translateX(${String(swipeDistance(state.dx, this.index, this.items.length, this.rtl()))}px)`);
            return;
        }
        if (this.drag === 'pull') {
            const image = this.slides[1].image;
            const dy = Math.max(0, state.dy);
            image?.style.setProperty('transform', `translate(${String(state.dx * 0.5)}px, ${String(dy)}px) scale(${String(pullScale(dy, this.stageBox.height))})`);
            const dim = pullDim(dy, this.stageBox.height);
            this.dim.style.setProperty('opacity', String(dim));
            for (const part of this.chromeParts()) {
                part.style.setProperty('opacity', String(this.chromeShown ? dim : 0));
            }
        }
    }

    private dragEnd(state: DragState, cancelled: boolean): void {
        const all = tokens();
        const mode = this.drag;
        this.drag = null;
        if (mode === 'pan') {
            return;
        }
        if (mode === 'swipe') {
            const offset = swipeDistance(state.dx, this.index, this.items.length, this.rtl());
            const outcome = cancelled ? 'stay' : swipeOutcome(state.dx, state.vx, this.stageBox.width, this.index, this.items.length, this.rtl());
            if (outcome === 'stay') {
                this.track.style.setProperty('transform', 'translateX(0px)');
                this.trackMotion = play(this.track, 'transform', [{ transform: `translateX(${String(offset)}px)` }, { transform: 'translateX(0px)' }], { duration: RETURN_MS, easing: all.navEase });
                return;
            }
            void this.switchTo(outcome === 'next' ? 1 : -1, offset);
            return;
        }
        if (mode === 'pull') {
            const image = this.slides[1].image;
            const dy = Math.max(0, state.dy);
            if (!cancelled && pullCloses(dy, state.vy, this.stageBox.height)) {
                const scale = pullScale(dy, this.stageBox.height);
                const width = this.imageBox.width;
                const height = this.imageBox.height;
                const placement: Placement = { x: state.dx * 0.5 + (width * (1 - scale)) / 2, y: dy + (height * (1 - scale)) / 2, scale };
                image?.style.removeProperty('will-change');
                void this.close('zoom', placement, pullDim(dy, this.stageBox.height));
                return;
            }
            const from = image?.style.getPropertyValue('transform') ?? '';
            image?.style.removeProperty('transform');
            image?.style.removeProperty('will-change');
            if (image !== null && from !== '') {
                play(image, 'transform', [{ transform: from }, { transform: 'translate(0px, 0px) scale(1)' }], { duration: RETURN_MS, easing: all.navEase });
            }
            const dim = Number(this.dim.style.getPropertyValue('opacity') || '1');
            this.dim.style.removeProperty('opacity');
            const back = play(this.dim, 'opacity', [{ opacity: dim }, { opacity: 1 }], { duration: RETURN_MS, easing: all.navEase });
            const target = this.chromeShown ? 1 : 0;
            for (const part of this.chromeParts()) {
                const current = this.chromeOpacity(part);
                part.style.setProperty('opacity', String(target));
                play(part, 'opacity', [{ opacity: current }, { opacity: target }], { duration: RETURN_MS, easing: all.navEase });
            }
            const tile = this.current()?.tile ?? null;
            void back.finished.then(() => {
                const owned = this.current()?.tile === tile && (this.drag === 'pull' || this.mode === 'closing');
                if (!owned) {
                    this.hideTile(tile, false);
                }
            });
        }
    }

    private pinchMove(state: PinchState): void {
        if (this.asciiArt !== null) {
            return;
        }
        const scale = Math.min(this.maxScale(), Math.max(0.6, this.pinchStart.scale * state.scale));
        const next = zoomAround(this.pinchStart, this.imageBox, state.cx, state.cy, scale, state.startCx, state.startCy);
        if (scale >= 1) {
            this.applyZoom(clampZoom(next, this.imageBox, this.stageBox, this.maxScale()));
        } else {
            this.applyZoom(next);
        }
    }

    private pinchEnd(): void {
        if (this.zoom.scale < 1) {
            this.zoomTo(NO_ZOOM, RETURN_MS);
            return;
        }
        this.applyZoom(clampZoom(this.zoom, this.imageBox, this.stageBox, this.maxScale()));
    }

    private key(event: KeyboardEvent): void {
        if (event.target instanceof HTMLInputElement || event.target instanceof HTMLTextAreaElement || this.mode !== 'open') {
            return;
        }
        const back = this.rtl() ? 'ArrowRight' : 'ArrowLeft';
        const forward = this.rtl() ? 'ArrowLeft' : 'ArrowRight';
        const centre = (): readonly [number, number] => [this.stageBox.left + this.stageBox.width / 2, this.stageBox.top + this.stageBox.height / 2];
        let handled = true;
        switch (event.key) {
            case back:
                this.step(-1);
                break;
            case forward:
                this.step(1);
                break;
            case 'Home':
                void this.jump(0);
                break;
            case 'End':
                void this.jump(this.items.length - 1);
                break;
            case '+':
            case '=': {
                const [x, y] = centre();
                this.zoomTo(zoomAround(this.zoom, this.imageBox, x, y, this.zoom.scale * 1.25), DOUBLE_ZOOM_MS);
                break;
            }
            case '-': {
                const [x, y] = centre();
                this.zoomTo(zoomAround(this.zoom, this.imageBox, x, y, this.zoom.scale / 1.25), DOUBLE_ZOOM_MS);
                break;
            }
            case '0':
                this.zoomTo(NO_ZOOM, DOUBLE_ZOOM_MS);
                break;
            default:
                handled = false;
        }
        if (handled) {
            event.preventDefault();
        }
    }

    private step(delta: -1 | 1): void {
        const target = this.index + delta;
        if (this.mode !== 'open' || target < 0 || target >= this.items.length) {
            return;
        }
        void this.switchTo(delta, 0);
    }

    private async jump(target: number): Promise<void> {
        if (this.mode !== 'open' || target === this.index || target < 0 || target >= this.items.length) {
            return;
        }
        const all = tokens();
        this.mode = 'opening';
        this.resetSlide();
        const current = this.slides[1].node;
        await play(current, 'opacity', [{ opacity: 1 }, { opacity: 0 }], { duration: 60, easing: all.fadeEase, fill: 'forwards' }).finished;
        stop(current, 'opacity');
        if (this.gone()) {
            return;
        }
        this.index = target;
        this.slides.forEach((slide) => {
            slide.index = -1;
        });
        this.fillSlides();
        play(this.slides[1].node, 'opacity', [{ opacity: 0 }, { opacity: 1 }], { duration: 120, easing: all.fadeEase });
        this.mode = 'open';
        this.afterSwitch();
    }

    private resetSlide(): void {
        this.applyZoom(NO_ZOOM);
        if (this.asciiArt !== null) {
            this.asciiArt = null;
            swapLabel(this.asciiButton, 'ascii');
            for (const node of Array.from(this.slides[1].node.querySelectorAll('.vw-ascii'))) {
                node.remove();
            }
            const image = this.slides[1].image;
            if (image !== null) {
                stop(image, 'opacity');
                image.style.removeProperty('opacity');
            }
        }
    }

    private async switchTo(delta: -1 | 1, from: number): Promise<void> {
        const all = tokens();
        const width = this.stageBox.width || innerWidth;
        const rtl = this.rtl();
        this.resetSlide();
        const target = -slideOffset(delta, width, rtl);
        this.mode = 'opening';
        if (reducedMotion()) {
            const current = this.slides[1].node;
            await play(current, 'opacity', [{ opacity: 1 }, { opacity: 0 }], { duration: 60, easing: all.fadeEase, fill: 'forwards' }).finished;
            stop(current, 'opacity');
            this.rotate(delta);
            play(this.slides[1].node, 'opacity', [{ opacity: 0 }, { opacity: 1 }], { duration: 120, easing: all.fadeEase });
            this.mode = 'open';
            this.afterSwitch();
            return;
        }
        this.track.style.setProperty('transform', `translateX(${String(target)}px)`);
        const motion = play(this.track, 'transform', [{ transform: `translateX(${String(from)}px)` }, { transform: `translateX(${String(target)}px)` }], { duration: settleDuration(target - from, width), easing: all.navEase });
        this.trackMotion = motion;
        await motion.finished;
        if (this.gone()) {
            return;
        }
        this.rotate(delta);
        this.mode = 'open';
        this.afterSwitch();
    }

    private rotate(delta: -1 | 1): void {
        const [prev, current, next] = this.slides;
        this.index += delta;
        const ordered: [Slide, Slide, Slide] = delta === 1 ? [current, next, prev] : [next, prev, current];
        this.slides[0] = ordered[0];
        this.slides[1] = ordered[1];
        this.slides[2] = ordered[2];
        const recycled = delta === 1 ? this.slides[2] : this.slides[0];
        recycled.index = -1;
        this.fillSlide(recycled, delta === 1 ? this.index + 1 : this.index - 1);
        this.layoutSlides(0);
        for (const slide of this.slides) {
            slide.node.dataset['slot'] = slide === this.slides[0] ? 'prev' : slide === this.slides[1] ? 'current' : 'next';
        }
        stop(this.track, 'transform');
    }

    private afterSwitch(): void {
        const image = this.slides[1].image;
        this.imageBox = image === null ? this.stageBox : viewportBox(image);
        this.zoom = NO_ZOOM;
        this.updateChrome();
        this.announce();
        void this.upgrade(this.index);
        this.preloadNeighbours();
    }

    private charWidth(): number {
        const probe = el('pre', { className: 'vw-ascii', text: '0'.repeat(40), attrs: { 'aria-hidden': 'true' } });
        probe.style.setProperty('position', 'absolute');
        probe.style.setProperty('visibility', 'hidden');
        this.slides[1].node.append(probe);
        const width = probe.getBoundingClientRect().width / 40;
        probe.remove();
        return width;
    }

    private async toggleAscii(): Promise<void> {
        const all = tokens();
        const slide = this.slides[1];
        const item = this.current();
        if (item === null || this.mode !== 'open') {
            return;
        }
        if (this.asciiArt !== null) {
            this.asciiArt = null;
            swapLabel(this.asciiButton, 'ascii');
            const pre = slide.node.querySelector('.vw-ascii');
            if (pre instanceof HTMLElement) {
                void play(pre, 'opacity', [{ opacity: 1 }, { opacity: 0 }], { duration: 60, easing: all.fadeEase, fill: 'forwards' }).finished.then(() => {
                    pre.remove();
                });
            }
            if (slide.image !== null) {
                slide.image.style.removeProperty('opacity');
                play(slide.image, 'opacity', [{ opacity: 0 }, { opacity: 1 }], { duration: 120, delay: 60, easing: all.fadeEase, fill: 'backwards' });
            }
            this.renderAsciiActions();
            return;
        }
        this.applyZoom(NO_ZOOM);
        swapLabel(this.asciiButton, 'photo');
        const index = this.index;
        const cols = asciiColumns(this.stageBox.width - 32, this.charWidth());
        let art: string;
        try {
            art = await item.ascii(cols);
        } catch {
            if (this.index === index) {
                swapLabel(this.asciiButton, 'ascii');
                this.status.textContent = t('lightboxAsciiFailed');
            }
            return;
        }
        if (this.index !== index || this.gone()) {
            return;
        }
        this.asciiArt = art;
        const pre = el('pre', { className: 'vw-ascii', text: art, attrs: { 'aria-hidden': 'true' } });
        pre.style.setProperty('grid-area', '1 / 1');
        slide.node.append(pre);
        if (slide.image !== null) {
            slide.image.style.setProperty('opacity', '0');
            play(slide.image, 'opacity', [{ opacity: 1 }, { opacity: 0 }], { duration: 60, easing: all.fadeEase });
        }
        play(pre, 'opacity', [{ opacity: 0 }, { opacity: 1 }], { duration: 120, delay: 60, easing: all.fadeEase, fill: 'backwards' });
        this.renderAsciiActions();
    }

    private renderAsciiActions(): void {
        const art = this.asciiArt;
        const item = this.current();
        this.sheetAscii.hidden = art === null;
        if (art === null || item === null) {
            this.sheetAscii.replaceChildren();
            return;
        }
        const copy = el('button', { className: 'linkish', attrs: { type: 'button' } }, [el('span', { className: 'w-set' }, [el('span', { attrs: { 'data-label': 'copy' }, text: `[ ${t('lightboxCopyAscii')} ]` }), el('span', { attrs: { 'data-label': 'copied', 'aria-hidden': 'true' }, text: `[ ${t('copied')} ]` })])]);
        copy.addEventListener('click', (event) => {
            if (!clipboardAvailable()) {
                return;
            }
            const fromKeys = !event.isTrusted;
            void navigator.clipboard.writeText(art).then(
                () => {
                    copyFeedback(copy, fromKeys, t('lightboxCopied'));
                },
                () => undefined,
            );
        });
        const make = el('button', { className: 'linkish', text: `[ ${t('lightboxMakePaste')} ]`, attrs: { type: 'button' } });
        make.addEventListener('click', () => {
            this.hooks.makePaste(art, item.protectedPhoto);
        });
        this.sheetAscii.replaceChildren(...(clipboardAvailable() ? [copy, this.doc.createTextNode(' ')] : []), make);
    }

    private openSheet(): void {
        if (this.sheetOpen || this.mode !== 'open') {
            return;
        }
        const all = tokens();
        this.sheetOpen = true;
        this.infoButton.setAttribute('aria-expanded', 'true');
        this.sheet.hidden = false;
        this.sheet.style.removeProperty('translate');
        const fits = this.sheet.scrollHeight <= this.sheet.clientHeight + 1;
        this.sheet.style.setProperty('touch-action', fits ? 'none' : 'pan-y');
        if (reducedMotion()) {
            play(this.sheet, 'opacity', [{ opacity: 0 }, { opacity: 1 }], { duration: all.reduced, easing: all.fadeEase });
        } else {
            play(this.sheet, 'transform', [{ translate: '0px 100%' }, { translate: '0px 0px' }], { duration: all.sheet, easing: all.navEase });
            play(this.sheet, 'clip', [{ clipPath: 'inset(0px 0px 100% 0px)' }, { clipPath: 'inset(0px 0px 0px 0px)' }], { duration: all.sheet, easing: all.navEase });
        }
        this.stage.style.setProperty('opacity', String(SHEET_DIM));
        play(this.stage, 'opacity', [{ opacity: 1 }, { opacity: SHEET_DIM }], { duration: all.sheet, easing: all.fadeEase });
        this.sheet.setAttribute('tabindex', '-1');
        this.sheet.focus({ preventScroll: true });
    }

    private closeSheet(fromDrag = 0): void {
        if (!this.sheetOpen) {
            return;
        }
        const all = tokens();
        this.sheetOpen = false;
        this.infoButton.setAttribute('aria-expanded', 'false');
        this.sheet.style.removeProperty('translate');
        this.sheet.style.removeProperty('clip-path');
        const out = reducedMotion()
            ? play(this.sheet, 'opacity', [{ opacity: 1 }, { opacity: 0 }], { duration: all.reduced, easing: all.fadeEase, fill: 'forwards' })
            : play(this.sheet, 'transform', [{ translate: `0px ${String(fromDrag)}px` }, { translate: '0px 100%' }], { duration: all.popOut, easing: all.fadeEase, fill: 'forwards' });
        if (!reducedMotion()) {
            play(this.sheet, 'clip', [{ clipPath: `inset(0px 0px ${String(fromDrag)}px 0px)` }, { clipPath: 'inset(0px 0px 100% 0px)' }], { duration: all.popOut, easing: all.fadeEase, fill: 'forwards' });
        }
        this.stage.style.removeProperty('opacity');
        play(this.stage, 'opacity', [{ opacity: SHEET_DIM }, { opacity: 1 }], { duration: all.popOut, easing: all.fadeEase });
        void out.finished.then(() => {
            if (!this.sheetOpen) {
                this.sheet.hidden = true;
                stopAll(this.sheet);
            }
        });
        this.infoButton.focus({ preventScroll: true });
    }

    async close(kind: 'zoom' | 'fade', from: Placement = IDENTITY, dimFrom = 1): Promise<void> {
        if (this.mode === 'closed' || this.mode === 'closing') {
            return;
        }
        const all = tokens();
        this.mode = 'closing';
        this.generation += 1;
        if (this.tapTimer !== null) {
            clearTimeout(this.tapTimer);
            this.tapTimer = null;
        }
        if (this.sheetOpen) {
            this.sheetOpen = false;
            this.sheet.hidden = true;
            this.stage.style.removeProperty('opacity');
        }
        if (this.historyPushed) {
            this.historyPushed = false;
            if (overlayEntry(history.state)) {
                history.back();
            }
        }
        const item = this.current();
        const tile = item?.tile ?? null;
        const image = this.slides[1].image;
        const reduced = reducedMotion();
        const tileBox = tile === null || !tile.isConnected ? null : viewportBox(tile);
        const motions: Motion[] = [];
        const start: Placement = from === IDENTITY && this.zoom.scale !== 1 ? { x: this.zoom.x, y: this.zoom.y, scale: this.zoom.scale } : from;
        stop(this.track, 'transform');
        this.track.style.setProperty('transform', 'translateX(0px)');
        this.dim.style.removeProperty('opacity');
        motions.push(play(this.dim, 'opacity', [{ opacity: dimFrom }, { opacity: 0 }], { duration: reduced || kind === 'fade' ? all.reduced : all.zoom, easing: all.fadeEase, fill: 'forwards' }));
        for (const part of this.chromeParts()) {
            if (part.getClientRects().length > 0) {
                motions.push(play(part, 'opacity', [{ opacity: this.chromeOpacity(part) }, { opacity: 0 }], { duration: CHROME_MS, easing: all.fadeEase, fill: 'forwards' }));
            }
        }
        if (image !== null) {
            image.style.removeProperty('transform');
            if (kind === 'zoom' && !reduced && tileBox !== null && inViewport(tileBox, { width: innerWidth, height: innerHeight }) && this.asciiArt === null) {
                const fit = tile?.closest('.ph-n1') !== null ? 'contain' : 'cover';
                const frame = tileFrame(this.imageBox, tileBox, fit);
                this.hideTile(tile, true);
                motions.push(zoomOut(image, start, frame.placement, frame.crop));
            } else {
                image.style.setProperty('transform-origin', '50% 50%');
                motions.push(
                    play(image, 'transform', [{ transform: `translate(${String(start.x)}px, ${String(start.y)}px) scale(${String(start.scale)})` }, { transform: `translate(${String(start.x)}px, ${String(start.y)}px) scale(${String(start.scale * 0.96)})` }], { duration: all.popOut, easing: all.fadeEase, fill: 'forwards' }),
                    play(image, 'opacity', [{ opacity: 1 }, { opacity: 0 }], { duration: reduced ? all.reduced : all.popOut, easing: all.fadeEase, fill: 'forwards' }),
                );
            }
        }
        await combine(motions).finished;
        this.hideTile(tile, false);
        this.finishClose(tile);
    }

    private finishClose(tile: HTMLElement | null): void {
        this.mode = 'closed';
        if (this.dialog.open) {
            this.dialog.close();
        }
        for (const part of [this.dim, this.bar, this.count, this.caption, this.prevButton, this.nextButton, this.track, this.sheet]) {
            stopAll(part);
            part.style.removeProperty('opacity');
            part.inert = false;
        }
        for (const slide of this.slides) {
            stopAll(slide.node);
            if (slide.image !== null) {
                stopAll(slide.image);
            }
            slide.node.replaceChildren();
            slide.image = null;
            slide.index = -1;
            slide.upgraded = false;
        }
        this.zoom = NO_ZOOM;
        this.asciiArt = null;
        this.status.textContent = '';
        this.dialog.style.removeProperty('opacity');
        if (tile !== null && tile.isConnected) {
            tile.focus({ preventScroll: true });
        }
    }

    destroy(): void {
        this.generation += 1;
        if (this.mode !== 'closed') {
            this.historyPushed = false;
            this.hideTile(this.current()?.tile ?? null, false);
            this.finishClose(null);
        }
        for (const loaded of this.loaded.values()) {
            loaded.release();
        }
        this.loaded.clear();
        this.pending.clear();
        this.items = [];
    }
}

const viewers = new WeakMap<Document, Viewer>();

export function viewerFor(doc: Document, hooks: ViewerHooks): Viewer {
    let viewer = viewers.get(doc);
    if (viewer === undefined) {
        viewer = new Viewer(doc, hooks);
        viewers.set(doc, viewer);
    } else {
        viewer.use(hooks);
    }
    return viewer;
}
