import { DM_WORKER, E2E_WORKER, INTEL_WORKER, MEDIA_WORKER } from 'virtual:doxland-client-assets';

import { endPageTasks } from '../lib/page-tasks';
import { pinnedWorkerFactory } from '../lib/e2e-client';
import { onFirstUse } from '../lib/first-use';
import { openKeyring, readKeyring, vaultOf } from '../lib/keyring';
import { bindPasteForms } from '../lib/paste-form';
import type { PhotoPipeline } from '../lib/photo-pipeline';
import { pinned } from '../nav/pages';
import { definePage } from '../nav/registry';

function clearProtected(form: HTMLFormElement): void {
    for (const input of Array.from(form.querySelectorAll('textarea, input[type=password], input#title, input[data-photos-alt]'))) {
        if (input instanceof HTMLTextAreaElement || input instanceof HTMLInputElement) {
            input.value = '';
        }
    }
}

definePage('paste-new', (ctx) => {
    const e2e = pinnedWorkerFactory(E2E_WORKER, 'doxland-e2e');
    const page = readKeyring();
    const unlocked = page === null ? Promise.resolve(false) : openKeyring(e2e, page, null).catch(() => false);
    const bound = bindPasteForms(ctx.root, e2e, pinnedWorkerFactory(INTEL_WORKER, 'doxland-intel'), page === null ? () => null : () => vaultOf(page), ctx.signal);
    const form = bound?.form ?? null;
    const dm = DM_WORKER;
    const seal = bound === null ? null : bound.kind === 'new' ? bound.encryption : bound.edit;
    let photos: PhotoPipeline | null = null;
    if (form !== null && seal !== null && dm !== null && form.querySelector('fieldset[data-crew][data-id]') !== null) {
        void unlocked.then(async (open) => {
            if (!open || ctx.signal.aborted) {
                return;
            }
            const crew = await pinned('crew-client', () => import('../lib/crew-client'));
            if (!ctx.signal.aborted) {
                crew.bindCrewForm(form, seal, dm);
            }
        });
    }
    const photoFields = form?.querySelector('fieldset[data-photos]:not([data-guest="1"])') ?? null;
    if (bound !== null && form !== null && photoFields instanceof HTMLElement) {
        const env = { e2e, media: pinnedWorkerFactory(MEDIA_WORKER, 'doxland-media') };
        const ready = pinned('photo-form', () => import('../lib/photo-form')).then((module) => {
            if (ctx.signal.aborted) {
                return;
            }
            if (bound.kind === 'new') {
                photos = module.bindNewPhotos(form, bound.encryption, env, ctx.signal);
            } else if (bound.edit !== null) {
                photos = module.bindEditPhotos(form, bound.edit, env, ctx.signal);
            }
        });
        onFirstUse(photoFields, () => ready, ctx.signal);
    }
    return {
        leaving: () => (bound?.draft?.unsaved() === true ? 'stay' : 'leave'),
        destroy: () => {
            bound?.draft?.flush();
            photos?.close();
            photos = null;
            const protectedForm = bound !== null && (bound.kind === 'encrypted_edit' || bound.encryption?.enabled === true);
            if (form !== null && protectedForm) {
                clearProtected(form);
            }
            endPageTasks();
        },
    };
});
