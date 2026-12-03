import { describe, expect, it } from 'vitest';

import { flush, mount, need } from '../test/dom';
import { until } from '../test/e2e-worker';
import type { WorkerFactory } from './e2e-client';
import { bindPhotoPage } from './photo-view';

const unused: WorkerFactory = () => {
    throw new Error('no worker without a key');
};

function lockedPage(withLabel: boolean): string {
    const island = { world: 'e2e', manifest: 'AAAA', slots: [{ att: 'f'.repeat(32), position: 0, variants: { display: { cap: 'D'.repeat(72), len: 4096 } } }] };
    return (
        '<section class="ph-block" id="photos">' +
        (withLabel ? '<p class="ph-panel meta" data-photos-locked hidden>this paste has encrypted photos</p>' : '') +
        `<ol class="ph-grid" data-slots="1"><li class="ph-cell"><button type="button" class="ph-view" data-att="${'f'.repeat(32)}" disabled></button></li></ol>` +
        '</section>' +
        `<script type="application/json" id="doxland-photos">${JSON.stringify(island)}</script>`
    );
}

describe('protected photos without a key', () => {
    it('hide the empty grid and show the one labelled block the page rendered', async () => {
        mount(lockedPage(true));
        const handle = bindPhotoPage(document, { e2e: unused, media: unused, opened: null, pasteId: 'Ab3dE5gH9jK1' });
        expect(handle).not.toBeNull();
        handle?.lock();
        await until(() => !need('p[data-photos-locked]', HTMLElement).hidden, 5_000);
        expect(need('.ph-grid', HTMLElement).hidden).toBe(true);
        expect(document.querySelectorAll('.ph-block p').length).toBe(1);
    });

    it('leave the grid alone when the page rendered no label', async () => {
        mount(lockedPage(false));
        bindPhotoPage(document, { e2e: unused, media: unused, opened: null, pasteId: 'Ab3dE5gH9jK1' })?.lock();
        await flush();
        expect(need('.ph-grid', HTMLElement).hidden).toBe(false);
        expect(document.querySelectorAll('.ph-block p').length).toBe(0);
    });
});
