import { el, localImage, query } from './dom';
import type { WorkerFactory } from './e2e-client';
import { t } from './i18n';
import { readIsland } from './islands';
import { createMediaClient } from './media-client';
import { ROLES } from './media-frame';
import { fetchBytes } from './photo-island';
import { startPhotoTask } from './photo-task-client';

const TOKEN = /^[A-Za-z0-9_-]{92}$/;
const CAP = /^[A-Za-z0-9_-]{72}$/;

export interface ReviewIsland {
    readonly token: string;
    readonly cap: string;
}

export function parseReviewIsland(value: unknown): ReviewIsland | null {
    if (typeof value !== 'object' || value === null) {
        return null;
    }
    const token: unknown = Reflect.get(value, 'token');
    const cap: unknown = Reflect.get(value, 'cap');
    if (typeof token !== 'string' || !TOKEN.test(token) || typeof cap !== 'string' || !CAP.test(cap)) {
        return null;
    }
    return { token, cap };
}

function hex(bytes: Uint8Array): string {
    return Array.from(bytes, (byte) => byte.toString(16).padStart(2, '0')).join('');
}

export async function bindPhotoReview(doc: Document, e2e: WorkerFactory, media: WorkerFactory): Promise<boolean> {
    const island = parseReviewIsland(readIsland('doxland-review-photo', 512));
    const target = query(doc, '[data-review-photo]', HTMLElement);
    if (island === null || target === null) {
        return false;
    }
    const client = createMediaClient(media);
    let bytes: Uint8Array<ArrayBuffer>;
    try {
        const fetched = await fetchBytes(`/e/${island.cap}`, 'ciphertext');
        if (fetched === null) {
            throw new Error('fetch');
        }
        const result = await startPhotoTask(e2e, { type: 'photo_review', token: island.token, envelope: fetched.bytes }, 'photo_reviewed', [fetched.bytes]).result;
        bytes = new Uint8Array(result.bytes);
        const probe = await client.probe(bytes);
        if ((probe.format !== 1 && probe.format !== 3) || probe.containerLen !== bytes.length) {
            throw new Error('type');
        }
        const url = URL.createObjectURL(new Blob([bytes], { type: probe.format === 1 ? 'image/jpeg' : 'image/webp' }));
        addEventListener('pagehide', () => {
            URL.revokeObjectURL(url);
        });
        target.replaceChildren(localImage(url, { attrs: { alt: '', width: String(probe.width), height: String(probe.height), decoding: 'async' } }));
    } catch {
        target.replaceChildren(el('p', { className: 'hint', text: t('photosUnreadable') }));
        return false;
    }
    const form = query(doc, 'form[data-block-image]', HTMLFormElement);
    const digest = form === null ? null : query(form, 'input[type=hidden][name=pixel_digest]', HTMLInputElement);
    const phash = form === null ? null : query(form, 'input[type=hidden][name=phash]', HTMLInputElement);
    if (form !== null && digest !== null && phash !== null) {
        let ready = false;
        form.addEventListener('submit', (event) => {
            if (ready) {
                return;
            }
            event.preventDefault();
            void client.transcode(bytes, ROLES.publicPaste).then(
                (result) => {
                    digest.value = hex(result.pixelDigest);
                    phash.value = result.phash.toString(16).padStart(16, '0');
                    ready = true;
                    form.requestSubmit();
                },
                () => {
                    target.append(el('p', { className: 'hint', text: t('photosErrorWorker') }));
                },
            );
        });
    }
    return true;
}
