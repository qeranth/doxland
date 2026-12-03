import { tokens } from '../motion/ease';
import { flip } from '../motion/flip';
import { followers, close as morphClose, open as morphOpen } from '../motion/morph';
import { read, rect, track } from '../motion/rects';
import { play, reducedMotion, stop } from '../motion/run';
import { enter } from '../motion/stagger';
import { el, localImage, queryAll, setLocalUrl } from './dom';
import type { WorkerFactory } from './e2e-client';
import type { OpenedSession } from './e2e-view';
import { withFragment } from './enhance';
import { currentFragment } from './fragment';
import { handOverArt } from './handover';
import { t } from './i18n';
import { readIsland } from './islands';
import { createMediaClient, type MediaClient } from './media-client';
import { PHOTO_MAX_COUNT, VARIANT_BY_NAME, type VariantCode } from './photo-constants';
import { displayVariant, fetchBytes, gridVariant, hexBytes, hexOf, ISLAND_MAX, largestVariant, parsePhotoIsland, slotVariant, type PhotoIsland, type ProtectedSlot, type PublicPhoto, type VariantName } from './photo-island';
import type { WirePhoto, WireSlotEnvelope } from './photo-protocol';
import { startPhotoTask } from './photo-task-client';
import { conceal, reveal } from './reveal';
import { viewerFor, type LoadedImage, type Viewer, type ViewerItem } from './viewer/viewer';

export function downloadBlob(blob: Blob, name: string): void {
    const url = URL.createObjectURL(blob);
    const link = el('a', { attrs: { download: name } });
    setLocalUrl(link, url);
    link.hidden = true;
    document.body.append(link);
    link.click();
    link.remove();
    setTimeout(() => {
        URL.revokeObjectURL(url);
    }, 0);
}

export interface PhotoPageEnv {
    readonly e2e: WorkerFactory;
    readonly media: WorkerFactory;
    readonly opened: ((listener: (session: OpenedSession) => void) => void) | null;
    readonly pasteId: string;
    readonly navigate?: (url: string) => void;
}

const PASTE_ID = /^[0-9A-Za-z]{12}$/;
const PROBE_FORMAT: Readonly<Record<1 | 2, number>> = { 1: 1, 2: 3 };
const TYPE_NAME: Readonly<Record<1 | 2, string>> = { 1: 'JPEG', 2: 'WebP' };
const IMAGE_FADE_MS = 200;
const ASPECT_MIN = 0.8;
const ASPECT_MAX = 2;
const COUNT_CLASS = /^ph-n[0-9]+$/;

export function countClass(count: number): string {
    return `ph-n${String(Math.max(1, Math.min(count, 10)))}`;
}

export function frameAspect(width: number, height: number): number | null {
    if (!(width > 0) || !(height > 0)) {
        return null;
    }
    return Math.round(Math.min(ASPECT_MAX, Math.max(ASPECT_MIN, width / height)) * 10_000) / 10_000;
}

export function fadeInImage(tile: HTMLElement, image: HTMLImageElement): void {
    const placeholder = tile.querySelector(':scope > .ph-ph');
    const finish = (): void => {
        if (placeholder instanceof HTMLElement && image.isConnected) {
            placeholder.remove();
        }
    };
    if (reducedMotion() || typeof image.animate !== 'function') {
        finish();
        return;
    }
    const all = tokens();
    void play(image, 'opacity', [{ opacity: 0 }, { opacity: 1 }], { duration: IMAGE_FADE_MS, easing: all.fadeEase }).finished.then(finish);
}

function revealWhenDecoded(tile: HTMLElement, image: HTMLImageElement): void {
    if (image.complete && image.naturalWidth > 0) {
        tile.querySelector(':scope > .ph-ph')?.remove();
        return;
    }
    image.style.setProperty('opacity', '0');
    const show = (): void => {
        image.style.removeProperty('opacity');
        fadeInImage(tile, image);
    };
    const decode = typeof image.decode === 'function' ? image.decode() : Promise.resolve();
    decode.then(show, () => {
        image.addEventListener('load', show, { once: true });
        image.addEventListener('error', show, { once: true });
    });
}

class PhotoPage {
    private readonly urls = new Set<string>();
    private media: MediaClient | null = null;

    constructor(
        private readonly doc: Document,
        private readonly grid: HTMLElement,
        private readonly env: PhotoPageEnv,
    ) {}

    lock(): void {
        const label = this.grid.parentElement?.querySelector('p[data-photos-locked]') ?? null;
        if (!(label instanceof HTMLElement) || this.grid.hidden || this.grid.querySelector('button[data-att]') === null) {
            return;
        }
        const more = this.grid.parentElement?.querySelector('.ph-more') ?? null;
        if (more instanceof HTMLElement) {
            more.hidden = true;
        }
        conceal(this.grid, () => {
            reveal(label);
        });
    }

    mediaClient(): MediaClient {
        this.media ??= createMediaClient(this.env.media);
        return this.media;
    }

    viewer(): Viewer {
        return viewerFor(this.doc, {
            makePaste: (art) => {
                handOverArt(art);
            },
            navigate: (url) => {
                if (this.env.navigate !== undefined) {
                    this.env.navigate(url);
                } else {
                    location.assign(url);
                }
            },
        });
    }

    track(url: string): () => void {
        this.urls.add(url);
        return () => {
            if (this.urls.delete(url)) {
                URL.revokeObjectURL(url);
            }
        };
    }

    releaseAll(): void {
        this.viewer().destroy();
        for (const url of this.urls) {
            URL.revokeObjectURL(url);
        }
        this.urls.clear();
    }

    reportUrl(att: string): string | null {
        return PASTE_ID.test(this.env.pasteId) ? `/p/${this.env.pasteId}/report/photo/${att}` : null;
    }

    async verified(bytes: ArrayBuffer, contentType: 1 | 2, width: number, height: number): Promise<Blob | null> {
        try {
            const probe = await this.mediaClient().probe(new Uint8Array(bytes));
            if (probe.format !== PROBE_FORMAT[contentType] || probe.width !== width || probe.height !== height || probe.containerLen !== bytes.byteLength) {
                return null;
            }
            return new Blob([bytes], { type: contentType === 1 ? 'image/jpeg' : 'image/webp' });
        } catch {
            return null;
        }
    }

    tiles(): HTMLButtonElement[] {
        return queryAll(this.grid, 'li.ph-cell > button.ph-view[data-att]', HTMLButtonElement);
    }

    bindShowAll(): void {
        const button = this.grid.parentElement?.querySelector('button[data-photos-all]') ?? null;
        if (!(button instanceof HTMLButtonElement)) {
            return;
        }
        button.addEventListener('click', () => {
            this.showAll();
        });
    }

    showAll(): void {
        const holder = this.grid.parentElement?.querySelector('.ph-more') ?? null;
        if (!this.grid.hasAttribute('data-collapsed')) {
            return;
        }
        const all = tokens();
        const hiddenBefore = queryAll(this.grid, ':scope > li.ph-cell', HTMLElement).filter((cell) => cell.getClientRects().length === 0);
        const from = read(this.grid).height;
        void morphOpen(this.grid, {
            from,
            change: () => {
                this.grid.removeAttribute('data-collapsed');
            },
        });
        enter(hiddenBefore, { delay: 40 });
        if (holder instanceof HTMLElement) {
            play(holder, 'opacity', [{ opacity: 1 }, { opacity: 0 }], { duration: all.out, easing: all.fadeEase, fill: 'forwards' });
            void morphClose(holder, {
                change: () => {
                    holder.hidden = true;
                    stop(holder, 'opacity');
                },
            });
        }
        hiddenBefore[0]?.querySelector('button')?.focus({ preventScroll: true });
    }

    bindPublic(items: readonly PublicPhoto[]): void {
        const shown = items.filter((item) => item.state === 'public' || item.held);
        const viewerItems: ViewerItem[] = [];
        const tiles: HTMLButtonElement[] = [];
        for (const tile of this.tiles()) {
            const item = shown.find((candidate) => candidate.att === tile.dataset['att']);
            if (item === undefined) {
                continue;
            }
            const image = tile.querySelector(':scope > img');
            if (image instanceof HTMLImageElement) {
                revealWhenDecoded(tile, image);
            }
            track(tile);
            tiles.push(tile);
            viewerItems.push(this.publicItem(item, tile, viewerItems.length));
        }
        tiles.forEach((tile, index) => {
            tile.addEventListener('click', (event) => {
                event.preventDefault();
                this.viewer().open(viewerItems, index);
            });
        });
        this.bindShowAll();
    }

    private publicItem(item: PublicPhoto, tile: HTMLButtonElement, index: number): ViewerItem {
        const best = largestVariant(item).url;
        const display = displayVariant(item).url;
        return {
            alt: item.alt,
            width: item.width,
            height: item.height,
            type: '',
            reportUrl: item.held ? null : this.reportUrl(item.att),
            protectedPhoto: false,
            tile,
            preview: () => {
                const image = tile.querySelector(':scope > img');
                return image instanceof HTMLImageElement && image.currentSrc !== '' ? new URL(image.currentSrc, location.href).pathname : null;
            },
            load: () => Promise.resolve({ url: best, release: () => undefined }),
            ascii: async (cols) => {
                const fetched = await fetchBytes(display, 'image');
                if (fetched === null) {
                    throw new Error('fetch');
                }
                return (await this.mediaClient().ascii(new Uint8Array(fetched.bytes), cols)).text;
            },
            download: async () => {
                const fetched = await fetchBytes(best, 'image');
                if (fetched !== null) {
                    downloadBlob(new Blob([fetched.bytes], { type: fetched.type }), `doxland-${this.env.pasteId}-${String(index + 1)}.${fetched.type === 'image/webp' ? 'webp' : 'jpg'}`);
                }
            },
        };
    }

    bindProtected(island: Extract<PhotoIsland, { world: 'e2e' }>): void {
        const manifest = island.manifest;
        const opened = this.env.opened;
        if (manifest === null || opened === null || island.slots.length === 0) {
            return;
        }
        const columnWidth = this.grid.clientWidth || this.doc.documentElement.clientWidth;
        const firstTile = this.tiles()[0];
        const tileWidth = (firstTile === undefined ? null : rect(firstTile)?.width) ?? columnWidth;
        const wanted = gridVariant(tileWidth, globalThis.devicePixelRatio || 1);
        const ordered = [...island.slots].sort((a, b) => a.position - b.position);
        const fetches = ordered.map((slot) => {
            const variant = slotVariant(slot, wanted);
            const cap = slot.variants[variant]?.cap ?? '';
            return { slot, variant, fetched: fetchBytes(`/e/${cap}`, 'ciphertext') };
        });
        this.bindShowAll();
        opened((session) => {
            void this.openProtected(session, manifest, fetches);
        });
    }

    private settleGrid(count: number, cells: readonly HTMLElement[]): void {
        for (const name of Array.from(this.grid.classList)) {
            if (COUNT_CLASS.test(name)) {
                this.grid.classList.remove(name);
            }
        }
        this.grid.classList.add(countClass(count));
        this.grid.dataset['count'] = String(count);
        const holder = this.grid.parentElement?.querySelector('.ph-more') ?? null;
        const button = holder?.querySelector('button[data-photos-all]') ?? null;
        if (count <= this.collapsedLimit()) {
            this.grid.removeAttribute('data-collapsed');
            if (holder instanceof HTMLElement) {
                holder.hidden = true;
            }
        } else if (button instanceof HTMLButtonElement) {
            button.textContent = `[ ${t('photosShowAll', { count })} ]`;
        }
        cells.forEach((cell, index) => {
            cell.dataset['pos'] = String(index);
        });
    }

    private collapsedLimit(): number {
        const width = this.grid.parentElement?.getBoundingClientRect().width ?? 0;
        return width >= 760 ? 12 : 9;
    }

    private async openProtected(session: OpenedSession, manifest: string, fetches: readonly { readonly slot: ProtectedSlot; readonly variant: VariantName; readonly fetched: Promise<{ readonly bytes: ArrayBuffer } | null> }[]): Promise<void> {
        const slots: WireSlotEnvelope[] = [];
        const order: string[] = [];
        for (const item of fetches) {
            const fetched = await item.fetched;
            if (fetched !== null) {
                slots.push({ att: hexBytes(item.slot.att), variant: VARIANT_BY_NAME[item.variant], envelope: fetched.bytes });
                order.push(item.slot.att);
            }
        }
        let photos: readonly WirePhoto[] = [];
        let images: readonly (ArrayBuffer | null)[] = [];
        try {
            const result = await startPhotoTask(this.env.e2e, { type: 'photos_open', keys: session.keys, manifest, envelopeId: session.document.id, maxCount: PHOTO_MAX_COUNT, slots }, 'photos_opened', slots.map((slot) => slot.envelope)).result;
            photos = result.photos;
            images = result.images;
        } catch {
            photos = [];
        }
        const byAtt = new Map<string, ArrayBuffer | null>(order.map((att, index) => [att, images[index] ?? null]));
        const shown = this.tiles();
        const tiles = new Map(shown.map((tile) => [tile.dataset['att'] ?? '', tile]));
        const real = photos
            .flatMap((photo) => {
                const att = hexOf(photo.att);
                const tile = tiles.get(att);
                return tile === undefined ? [] : [{ photo, att, tile }];
            })
            .sort((a, b) => shown.indexOf(a.tile) - shown.indexOf(b.tile));
        if (real.length === 0) {
            for (const tile of tiles.values()) {
                tile.querySelector(':scope > .ph-ph')?.remove();
                tile.append(el('span', { className: 'ph-unreadable', text: t('photosUnreadable') }));
            }
            return;
        }
        const keep = new Set(real.map((item) => item.att));
        const cells: HTMLElement[] = [];
        const dropped: HTMLElement[] = [];
        for (const [att, tile] of tiles) {
            const cell = tile.closest('li.ph-cell');
            if (!(cell instanceof HTMLElement)) {
                continue;
            }
            if (keep.has(att)) {
                cells.push(cell);
            } else {
                dropped.push(cell);
            }
        }
        const moving = [...cells.filter((cell) => cell.getClientRects().length > 0), ...followers(this.grid)];
        void flip(
            moving,
            () => {
                for (const cell of dropped) {
                    cell.remove();
                }
                this.settleGrid(real.length, cells);
            },
            { scale: true },
        );
        const viewerItems: ViewerItem[] = real.map((item, index) => {
            const alt = item.photo.alt === '' ? t('photosAltDefault', { n: index + 1, count: real.length }) : item.photo.alt;
            item.tile.setAttribute('aria-label', alt);
            track(item.tile);
            return this.protectedItem(item.photo, index, fetches.find((entry) => entry.slot.att === item.att)?.slot ?? null, session, manifest, item.tile);
        });
        await Promise.all(
            real.map(async (item, index) => {
                const tile = item.tile;
                const bytes = byAtt.get(item.att) ?? null;
                const variant = fetches.find((entry) => entry.slot.att === item.att)?.variant ?? 'display';
                const entry = item.photo.variants.find((candidate) => candidate.variant === VARIANT_BY_NAME[variant]);
                const blob = bytes === null || entry === undefined ? null : await this.verified(bytes, item.photo.contentType, entry.width, entry.height);
                if (blob === null) {
                    tile.querySelector(':scope > .ph-ph')?.remove();
                    tile.append(el('span', { className: 'ph-unreadable', text: t('photosUnreadable') }));
                    return;
                }
                const url = URL.createObjectURL(blob);
                this.track(url);
                const image = localImage(url, { attrs: { alt: tile.getAttribute('aria-label') ?? '', width: String(entry?.width ?? 1), height: String(entry?.height ?? 1), decoding: 'async' } });
                image.style.setProperty('opacity', '0');
                if (real.length === 1) {
                    this.shapeSingle(tile, item.photo.width, item.photo.height);
                }
                tile.append(image);
                await (typeof image.decode === 'function' ? image.decode().catch(() => undefined) : Promise.resolve());
                image.style.removeProperty('opacity');
                fadeInImage(tile, image);
                tile.disabled = false;
                tile.addEventListener('click', (event) => {
                    event.preventDefault();
                    this.viewer().open(viewerItems, index);
                });
            }),
        );
    }

    private shapeSingle(tile: HTMLButtonElement, width: number, height: number): void {
        const aspect = frameAspect(width, height);
        if (aspect === null || tile.dataset['ar'] === String(aspect)) {
            return;
        }
        const box = tile.getBoundingClientRect();
        if (box.top < 0) {
            return;
        }
        const before = box.height;
        const change = (): void => {
            tile.dataset['ar'] = String(aspect);
        };
        const after = box.width / aspect;
        if (reducedMotion() || Math.abs(after - before) < 1) {
            change();
            return;
        }
        if (after > before) {
            void morphOpen(tile, { from: before, change });
        } else {
            void morphClose(tile, { to: after, change });
        }
    }

    private protectedItem(photo: WirePhoto, index: number, slot: ProtectedSlot | null, session: OpenedSession, manifest: string, tile: HTMLButtonElement): ViewerItem {
        const att = hexOf(photo.att);
        const best: VariantName = slot?.variants.full !== undefined && photo.variants.some((variant) => variant.variant === 2) ? 'full' : 'display';
        const open = async (variant: VariantName): Promise<{ readonly bytes: ArrayBuffer; readonly entry: { readonly width: number; readonly height: number } } | null> => {
            const cap = slot?.variants[variant]?.cap;
            const code: VariantCode = VARIANT_BY_NAME[variant];
            const entry = photo.variants.find((candidate) => candidate.variant === code);
            if (cap === undefined || entry === undefined) {
                return null;
            }
            const fetched = await fetchBytes(`/e/${cap}`, 'ciphertext');
            if (fetched === null) {
                return null;
            }
            const result = await startPhotoTask(this.env.e2e, { type: 'photos_open', keys: session.keys, manifest, envelopeId: session.document.id, maxCount: PHOTO_MAX_COUNT, slots: [{ att: photo.att, variant: code, envelope: fetched.bytes }] }, 'photos_opened', [fetched.bytes]).result;
            const bytes = result.images[0] ?? null;
            return bytes === null ? null : { bytes, entry };
        };
        return {
            alt: photo.alt,
            width: photo.width,
            height: photo.height,
            type: TYPE_NAME[photo.contentType],
            reportUrl: withKey(this.reportUrl(att)),
            protectedPhoto: true,
            tile,
            preview: () => {
                const image = tile.querySelector(':scope > img');
                return image instanceof HTMLImageElement ? image.getAttribute('src') : null;
            },
            load: async (): Promise<LoadedImage> => {
                const opened = await open(best);
                const blob = opened === null ? null : await this.verified(opened.bytes, photo.contentType, opened.entry.width, opened.entry.height);
                if (blob === null) {
                    throw new Error('unreadable');
                }
                const url = URL.createObjectURL(blob);
                return { url, release: this.track(url) };
            },
            ascii: async (cols) => {
                const opened = await open('display');
                if (opened === null) {
                    throw new Error('unreadable');
                }
                return (await this.mediaClient().ascii(new Uint8Array(opened.bytes), cols)).text;
            },
            download: async () => {
                const opened = await open(best);
                const blob = opened === null ? null : await this.verified(opened.bytes, photo.contentType, opened.entry.width, opened.entry.height);
                if (blob !== null) {
                    downloadBlob(blob, `doxland-${String(index + 1)}.${photo.contentType === 1 ? 'jpg' : 'webp'}`);
                }
            },
        };
    }
}

function withKey(url: string | null): string | null {
    const fragment = currentFragment();
    return url === null || fragment === '' ? url : withFragment(url, fragment);
}

export interface PhotoPageHandle {
    lock(): void;
    releaseAll(): void;
}

export function bindPhotoPage(doc: Document, env: PhotoPageEnv): PhotoPageHandle | null {
    const island = parsePhotoIsland(readIsland('doxland-photos', ISLAND_MAX));
    const grid = doc.querySelector('.ph-grid');
    if (island === null || !(grid instanceof HTMLElement)) {
        return null;
    }
    const page = new PhotoPage(doc, grid, env);
    if (island.world === 'public') {
        page.bindPublic(island.items);
    } else {
        page.bindProtected(island);
    }
    return page;
}
