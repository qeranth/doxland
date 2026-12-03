import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { instantAnimations } from '../../test/animation';
import { localImage, setLocalUrl } from '../dom';
import type { WorkerFactory } from '../e2e-client';
import { parsePhotoIsland, slotVariant } from '../photo-island';
import { bindPhotoPage } from '../photo-view';
import { Viewer, type ViewerItem } from './viewer';

const ATT = 'ab'.repeat(16);
const CAP = 'C'.repeat(72);

function settle(ms = 0): Promise<void> {
    return new Promise((resolve) => {
        setTimeout(resolve, ms);
    });
}

interface Tracked extends ViewerItem {
    readonly released: () => number;
}

function item(alt: string, fail = false, tile: HTMLElement | null = null): Tracked {
    let released = 0;
    return {
        alt,
        width: 640,
        height: 480,
        type: 'JPEG',
        reportUrl: alt === '' ? null : `/p/Fixture00001/report/photo/${ATT}`,
        protectedPhoto: false,
        tile,
        preview: () => null,
        load: () =>
            fail
                ? Promise.reject(new Error('unreadable'))
                : Promise.resolve({
                      url: `blob:photo-${alt}`,
                      release: () => {
                          released += 1;
                      },
                  }),
        ascii: (cols) => Promise.resolve('#'.repeat(cols)),
        download: () => Promise.resolve(),
        released: () => released,
    };
}

function press(target: HTMLElement, key: string): void {
    target.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true }));
}

function hooks(handed: string[] = [], went: string[] = []): ConstructorParameters<typeof Viewer>[1] {
    return {
        makePaste: (art) => {
            handed.push(art);
        },
        navigate: (url) => {
            went.push(url);
        },
    };
}

let restore: () => void = () => undefined;

beforeEach(() => {
    restore = instantAnimations();
    vi.stubGlobal('matchMedia', (query: string) => ({ matches: query.includes('reduce'), media: query, addEventListener: () => undefined, removeEventListener: () => undefined }));
    history.replaceState({ dx: 1, k: '0a0b0c0d', i: 3 }, '', '/p/Fixture00001');
});

afterEach(() => {
    restore();
    document.body.replaceChildren();
});

async function opened(viewer: Viewer, items: readonly ViewerItem[], index: number): Promise<void> {
    viewer.open(items, index);
    await settle(200);
}

describe('photo islands and local addresses', () => {
    it('reads only well-formed public and protected islands', () => {
        const serve = `/i/${'S'.repeat(22)}`;
        const thumb = { name: 'thumb', width: 320, height: 240, url: `${serve}/thumb` };
        const display = { name: 'display', width: 640, height: 480, url: `${serve}/display` };
        const publicPhoto = { att: ATT, position: 0, width: 640, height: 480, caption: 'a cat', state: 'public', variants: [thumb, display] };
        expect(parsePhotoIsland({ world: 'public', items: [publicPhoto] })).toMatchObject({ world: 'public', items: [{ width: 640, alt: 'a cat', held: false, variants: [{ name: 'thumb' }, { name: 'display', url: `${serve}/display` }] }] });
        expect(parsePhotoIsland({ world: 'public', items: [{ ...publicPhoto, variants: [{ ...thumb, url: `${serve}/display` }] }] })).toMatchObject({ items: [{ variants: [{ name: 'thumb', url: `${serve}/display` }] }] });
        const held = { ...publicPhoto, state: 'review', variants: [{ ...display, url: '/p/Ab3dE5gH9jK1/photos/0/display' }] };
        expect(parsePhotoIsland({ world: 'public', items: [held] })).toMatchObject({ items: [{ held: true }] });
        expect(parsePhotoIsland({ world: 'public', items: [{ ...publicPhoto, variants: [] }] })).toBeNull();
        expect(parsePhotoIsland({ world: 'public', items: [{ ...publicPhoto, variants: [display, thumb] }] })).toBeNull();
        expect(parsePhotoIsland({ world: 'public', items: [{ ...publicPhoto, variants: [thumb, { ...display, url: '/p/Ab3dE5gH9jK1/photos/0/display' }] }] })).toBeNull();
        for (const url of ['https://elsewhere.example/i/x/display', '//elsewhere.example/i/x', `${serve}/display?x=1`, 'javascript:alert(1)', `${serve}/../display`]) {
            expect(parsePhotoIsland({ world: 'public', items: [{ ...publicPhoto, variants: [{ ...display, url }] }] })).toBeNull();
        }
        expect(parsePhotoIsland({ world: 'public', items: [{ ...publicPhoto, att: 'x' }] })).toBeNull();
        expect(parsePhotoIsland({ world: 'public', items: [{ ...publicPhoto, state: 'odd' }] })).toBeNull();
        expect(parsePhotoIsland({ world: 'public', items: [{ ...publicPhoto, caption: 7 }] })).toBeNull();
        const slot = { att: ATT, position: 1, variants: { display: { cap: CAP, len: 4096 } } };
        expect(parsePhotoIsland({ world: 'e2e', manifest: 'AAAA', slots: [slot] })).toMatchObject({ world: 'e2e', slots: [{ position: 1 }] });
        expect(parsePhotoIsland({ world: 'e2e', manifest: 'AA+A', slots: [slot] })).toBeNull();
        expect(parsePhotoIsland({ world: 'e2e', manifest: null, slots: [{ ...slot, variants: { display: { cap: CAP, len: 0 } } }] })).toBeNull();
        expect(slotVariant({ att: ATT, position: 0, variants: { display: { cap: CAP, len: 1 } } }, 'thumb')).toBe('display');
    });

    it('sets image and link addresses only to object URLs and same-origin paths', () => {
        const link = document.createElement('a');
        setLocalUrl(link, '/report/photo/x');
        expect(link.getAttribute('href')).toBe('/report/photo/x');
        for (const url of ['javascript:void(0)', '//elsewhere.example/x', '/\\elsewhere.example', 'https://elsewhere.example/', 'data:image/png;base64,AAAA']) {
            expect(() => {
                setLocalUrl(link, url);
            }).toThrow();
        }
        expect(localImage('blob:http://localhost/1').getAttribute('src')).toBe('blob:http://localhost/1');
    });
});

describe('the viewer', () => {
    it('opens on the chosen photo with one toolbar of five actions in order, focuses close and steps with the keys', async () => {
        const items = [item('first'), item('second'), item('')];
        const viewer = new Viewer(document, hooks());
        await opened(viewer, items, 1);
        const dialog = viewer.dialog;
        expect(dialog.open).toBe(true);
        expect(Array.from(dialog.querySelectorAll('.vw-bar > .vw-act'), (node) => node.getAttribute('data-act'))).toEqual(['close', 'download', 'ascii', 'report', 'info']);
        expect(document.activeElement?.getAttribute('data-act')).toBe('close');
        expect(dialog.querySelector('.vw-count bdi')?.textContent).toBe('2 / 3');
        expect(dialog.querySelector('.vw-count bdi')?.getAttribute('dir')).toBe('ltr');
        expect(dialog.querySelector('[data-slot="current"] img.vw-img')?.getAttribute('src')).toBe('blob:photo-second');
        expect(dialog.querySelector('.vw-caption')?.textContent).toBe('second');
        expect(dialog.querySelector('[role="status"]')?.textContent).toBe('photo 2 of 3. second');
        press(dialog, 'ArrowRight');
        await settle(50);
        expect(dialog.querySelector('.vw-count bdi')?.textContent).toBe('3 / 3');
        expect(dialog.querySelector<HTMLAnchorElement>('a.vw-act')?.hidden).toBe(true);
        expect(dialog.querySelector<HTMLButtonElement>('[data-side="next"]')?.disabled).toBe(true);
        press(dialog, 'Home');
        await settle(50);
        expect(dialog.querySelector('[data-slot="current"] img.vw-img')?.getAttribute('src')).toBe('blob:photo-first');
        expect(dialog.querySelector<HTMLButtonElement>('[data-side="prev"]')?.disabled).toBe(true);
    });

    it('pushes one history entry for the open viewer and closes on back without a fragment request', async () => {
        const viewer = new Viewer(document, hooks());
        const length = history.length;
        await opened(viewer, [item('one')], 0);
        expect(history.length).toBe(length + 1);
        expect(history.state).toEqual({ dx: 1, k: '0a0b0c0d', i: 3, viewer: true });
        history.replaceState({ dx: 1, k: '0a0b0c0d', i: 3 }, '', location.href);
        dispatchEvent(new PopStateEvent('popstate', { state: history.state }));
        await settle(50);
        expect(viewer.isOpen()).toBe(false);
        expect(viewer.dialog.open).toBe(false);
    });

    it('zooms with the keys within its bounds and resets on the next photo', async () => {
        const viewer = new Viewer(document, hooks());
        await opened(viewer, [item('one'), item('two')], 0);
        const image = (): HTMLImageElement | null => viewer.dialog.querySelector('[data-slot="current"] img.vw-img');
        for (let index = 0; index < 20; index += 1) {
            press(viewer.dialog, '+');
        }
        expect(image()?.style.getPropertyValue('transform')).toContain('scale(');
        press(viewer.dialog, '0');
        expect(image()?.style.getPropertyValue('transform')).toBe('');
        press(viewer.dialog, '+');
        press(viewer.dialog, 'ArrowRight');
        await settle(50);
        expect(image()?.style.getPropertyValue('transform')).toBe('');
    });

    it('shows the ASCII view in the slide over the kept image and offers its actions in the info sheet', async () => {
        const handed: string[] = [];
        const viewer = new Viewer(document, hooks(handed));
        await opened(viewer, [item('art')], 0);
        const ascii = viewer.dialog.querySelector<HTMLButtonElement>('[data-act="ascii"]');
        ascii?.click();
        await settle(20);
        const art = viewer.dialog.querySelector('[data-slot="current"] pre.vw-ascii');
        expect(art?.textContent).toMatch(/^#{40,160}$/);
        expect(art?.getAttribute('aria-hidden')).toBe('true');
        expect(viewer.dialog.querySelector('[data-slot="current"] img.vw-img')).not.toBeNull();
        expect(ascii?.querySelector('[data-label="photo"]')?.hasAttribute('aria-hidden')).toBe(false);
        viewer.dialog.querySelector<HTMLButtonElement>('[data-act="info"]')?.click();
        await settle(20);
        expect(viewer.dialog.querySelector<HTMLElement>('.vw-sheet')?.hidden).toBe(false);
        expect(viewer.dialog.querySelector('.vw-desc')?.textContent).toBe('art');
        const make = [...viewer.dialog.querySelectorAll<HTMLButtonElement>('.vw-ascii-acts button')].at(-1);
        make?.click();
        expect(handed).toEqual([art?.textContent]);
        ascii?.click();
        await settle(20);
        expect(viewer.dialog.querySelector('pre.vw-ascii')).toBeNull();
    });

    it('says a photo is unreadable and disables download instead of showing a broken image', async () => {
        const viewer = new Viewer(document, hooks());
        await opened(viewer, [item('broken', true)], 0);
        expect(viewer.dialog.querySelector('[data-slot="current"] img')).toBeNull();
        expect(viewer.dialog.querySelector('[data-slot="current"] .vw-unreadable')?.textContent).toBe('this photo cannot be shown');
        expect(viewer.dialog.querySelector<HTMLButtonElement>('[data-act="download"]')?.disabled).toBe(true);
    });

    it('reports through in-place navigation after closing, and releases every object URL on destroy', async () => {
        const went: string[] = [];
        const tile = document.createElement('button');
        document.body.append(tile);
        const first = item('one', false, tile);
        const viewer = new Viewer(document, hooks([], went));
        await opened(viewer, [first], 0);
        expect(viewer.dialog.querySelector('a.vw-act')?.getAttribute('href')).toBe(`/p/Fixture00001/report/photo/${ATT}`);
        viewer.dialog.querySelector<HTMLAnchorElement>('a.vw-act')?.dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true, button: 0 }));
        await settle(50);
        expect(went).toEqual([`/p/Fixture00001/report/photo/${ATT}`]);
        expect(viewer.isOpen()).toBe(false);
        expect(document.activeElement).toBe(tile);
        viewer.destroy();
        expect(first.released()).toBe(1);
    });
});

describe('public photo page', () => {
    it('opens the viewer from a grid tile and upgrades to the best served variant', async () => {
        const island = document.createElement('script');
        island.type = 'application/json';
        island.id = 'doxland-photos';
        island.textContent = JSON.stringify({
            world: 'public',
            items: [
                {
                    att: ATT,
                    position: 0,
                    width: 800,
                    height: 600,
                    caption: 'harbour at dusk',
                    state: 'public',
                    variants: ['thumb', 'display', 'full'].map((name) => ({ name, width: 800, height: 600, url: `/i/${'S'.repeat(22)}/${name}` })),
                },
                { att: 'cd'.repeat(16), position: 1, width: 800, height: 600, caption: '', state: 'review', variants: [{ name: 'display', width: 800, height: 600, url: `/i/${'T'.repeat(22)}/display` }] },
            ],
        });
        const grid = document.createElement('ol');
        grid.className = 'ph-grid ph-n2';
        const cell = document.createElement('li');
        cell.className = 'ph-cell';
        const tile = document.createElement('button');
        tile.className = 'ph-view';
        tile.dataset['att'] = ATT;
        cell.append(tile);
        grid.append(cell);
        document.body.append(island, grid);
        const never: WorkerFactory = () => Promise.reject(new Error('no worker'));
        expect(bindPhotoPage(document, { e2e: never, media: never, opened: null, pasteId: 'Fixture00001' })).not.toBeNull();
        tile.click();
        await settle(250);
        const dialog = document.querySelector<HTMLDialogElement>('dialog.viewer');
        expect(dialog?.open).toBe(true);
        expect(dialog?.querySelector('[data-slot="current"] img.vw-img')?.getAttribute('src')).toBe(`/i/${'S'.repeat(22)}/full`);
        expect(dialog?.querySelector('[data-slot="current"] img.vw-img')?.getAttribute('alt')).toBe('harbour at dusk');
        expect(dialog?.querySelector('a.vw-act')?.getAttribute('href')).toBe(`/p/Fixture00001/report/photo/${ATT}`);
        expect(dialog?.querySelector<HTMLElement>('[data-side="next"]')?.hidden).toBe(true);
    });
});
