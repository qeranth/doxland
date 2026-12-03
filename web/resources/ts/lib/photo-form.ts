import { layer } from '../motion/ink';
import { query } from './dom';
import { cryptoAvailable, type WorkerFactory } from './e2e-client';
import type { EditController } from './e2e-edit';
import type { EncryptController } from './e2e-form';
import { t } from './i18n';
import { csrfToken, readIsland } from './islands';
import { createMediaClient } from './media-client';
import { VARIANT_BY_NAME } from './photo-constants';
import { PhotoPipeline, type PipelineEnv, type PipelineHost, type World } from './photo-pipeline';
import { PhotoSessionClient } from './photo-session-client';
import { fetchBytes, hexBytes, hexOf, parsePhotoIsland, type ProtectedSlot } from './photo-island';
import { conceal, reveal } from './reveal';
import { gateFor } from './submit-gate';
import { browserUploadEnvironment } from './uploader';

export interface PhotoFormEnv {
    readonly e2e: WorkerFactory;
    readonly media: WorkerFactory;
}

const BITMAP_PX = 208;

function count(value: string | undefined, fallback: number, max: number): number {
    const parsed = Number(value);
    return value !== undefined && /^[0-9]{1,6}$/.test(value) && parsed <= max ? parsed : fallback;
}

async function bitmap(blob: Blob): Promise<ImageBitmap | null> {
    if (typeof createImageBitmap !== 'function') {
        return null;
    }
    try {
        return await createImageBitmap(blob, { imageOrientation: 'from-image', resizeWidth: BITMAP_PX * 2, resizeQuality: 'medium' });
    } catch {
        return null;
    }
}

function files(list: FileList | null): Blob[] {
    return list === null ? [] : [...list];
}

function pipelineEnv(env: PhotoFormEnv): PipelineEnv {
    return {
        media: createMediaClient(env.media),
        session: () => new PhotoSessionClient(env.e2e),
        upload: browserUploadEnvironment(csrfToken),
        bitmap,
        random: (length) => crypto.getRandomValues(new Uint8Array(length)),
    };
}

function bindIntake(form: HTMLFormElement, fieldset: HTMLFieldSetElement, pipeline: PhotoPipeline, status: HTMLElement | null, signal: AbortSignal | null): void {
    let warned = false;
    const add = (blobs: Blob[]): void => {
        if (blobs.length === 0) {
            return;
        }
        if (pipeline.publicBlocked()) {
            pipeline.add(blobs);
            return;
        }
        pipeline.add(blobs);
        if (!warned && status !== null) {
            warned = true;
            status.textContent = t('photosNotInDrafts');
        }
    };
    for (const [buttonSelector, inputSelector] of [
        ['button[data-photos-add]', 'input[type=file][data-photos-input]'],
        ['button[data-photos-camera-add]', 'input[type=file][data-photos-camera]'],
    ] as const) {
        const button = query(fieldset, buttonSelector, HTMLButtonElement);
        const input = query(fieldset, inputSelector, HTMLInputElement);
        if (input === null) {
            continue;
        }
        input.removeAttribute('name');
        button?.addEventListener('click', (event) => {
            event.preventDefault();
            if (pipeline.publicBlocked()) {
                pipeline.add([]);
                return;
            }
            input.click();
        });
        input.addEventListener('change', () => {
            add(files(input.files));
            input.value = '';
        });
    }
    const zone = query(fieldset, 'button[data-photos-add]', HTMLButtonElement);
    const dragging = (on: boolean): void => {
        if (fieldset.hasAttribute('data-dragging') !== on && zone !== null) {
            layer(zone, 'accent', on, true);
        }
        fieldset.toggleAttribute('data-dragging', on);
        if (on && status !== null) {
            status.textContent = t('photosDrop');
        }
    };
    const hasFiles = (event: DragEvent): boolean => event.dataTransfer !== null && [...event.dataTransfer.types].includes('Files');
    form.addEventListener('dragover', (event) => {
        if (hasFiles(event)) {
            event.preventDefault();
            dragging(true);
        }
    });
    form.addEventListener('dragleave', (event) => {
        if (event.relatedTarget === null || !(event.relatedTarget instanceof Node) || !form.contains(event.relatedTarget)) {
            dragging(false);
        }
    });
    form.addEventListener('drop', (event) => {
        if (!hasFiles(event)) {
            return;
        }
        event.preventDefault();
        dragging(false);
        add(files(event.dataTransfer?.files ?? null));
    });
    form.addEventListener('paste', (event) => {
        const items = event.clipboardData?.items;
        if (items === undefined) {
            return;
        }
        const pasted = [...items].filter((item) => item.kind === 'file').flatMap((item) => {
            const file = item.getAsFile();
            return file === null ? [] : [file];
        });
        if (pasted.length > 0) {
            event.preventDefault();
            add(pasted);
        }
    });
    addEventListener(
        'offline',
        () => {
            if (status !== null && pipeline.count > 0) {
                status.textContent = t('photosOffline');
            }
        },
        signal === null ? {} : { signal },
    );
}

function publicOffLine(form: HTMLFormElement, fieldset: HTMLFieldSetElement): (on: boolean) => void {
    const line = query(fieldset, 'p[data-photos-public-off]', HTMLElement);
    if (line === null) {
        return () => undefined;
    }
    query(line, 'button[data-photos-use-link]', HTMLButtonElement)?.addEventListener('click', () => {
        const card = form.querySelector('fieldset[data-who] input[type=radio][name=visibility][value=unlisted]');
        if (card instanceof HTMLInputElement && !card.disabled) {
            card.checked = true;
            card.dispatchEvent(new Event('change', { bubbles: true }));
        }
        query(fieldset, 'button[data-photos-add]', HTMLButtonElement)?.focus();
    });
    return (on) => {
        if (on) {
            reveal(line);
        } else {
            conceal(line);
        }
    };
}

function parts(fieldset: HTMLFieldSetElement): ConstructorParameters<typeof PhotoPipeline>[0] | null {
    const list = query(fieldset, 'ul.ph-tiles', HTMLUListElement);
    if (list === null) {
        return null;
    }
    const alt = query(fieldset, 'input[data-photos-alt]', HTMLInputElement);
    if (alt !== null) {
        alt.removeAttribute('name');
        alt.spellcheck = false;
        alt.setAttribute('autocorrect', 'off');
        alt.setAttribute('autocapitalize', 'off');
        alt.disabled = true;
    }
    const label = alt === null || alt.id === '' ? null : fieldset.querySelector(`label[for="${alt.id}"]`);
    return {
        fieldset,
        list,
        status: query(fieldset, '[data-photos-status]', HTMLElement),
        summary: query(fieldset, '[data-photos-summary]', HTMLElement),
        alt,
        altLabel: label instanceof HTMLElement ? label : null,
    };
}

function config(fieldset: HTMLFieldSetElement): ConstructorParameters<typeof PhotoPipeline>[1] {
    return {
        max: count(fieldset.dataset['max'], 8, 32),
        slotsLeft: count(fieldset.dataset['slotsLeft'], 0, 100_000),
        photosLeft: count(fieldset.dataset['photosLeft'], 0, 100_000),
        publicOff: fieldset.dataset['publicOff'] === '1',
    };
}

function usable(fieldset: HTMLFieldSetElement): boolean {
    if (fieldset.dataset['guest'] === '1') {
        return false;
    }
    if (!cryptoAvailable()) {
        for (const button of fieldset.querySelectorAll('button[data-photos-add], button[data-photos-camera-add]')) {
            if (button instanceof HTMLButtonElement) {
                button.disabled = true;
            }
        }
        return false;
    }
    return true;
}

export function bindNewPhotos(form: HTMLFormElement, encryption: EncryptController | null, env: PhotoFormEnv, signal: AbortSignal | null = null): PhotoPipeline | null {
    const fieldset = query(form, 'fieldset[data-photos]', HTMLFieldSetElement);
    const pieces = fieldset === null ? null : parts(fieldset);
    if (fieldset === null || pieces === null || !usable(fieldset)) {
        return null;
    }
    const listeners: ((world: World) => void)[] = [];
    const host: PipelineHost = {
        world: () => (encryption === null || encryption.enabled ? 'e2e' : 'public'),
        onWorld: (listener) => {
            listeners.push(listener);
        },
        seal: encryption,
        changed: () => undefined,
        blocked: publicOffLine(form, fieldset),
    };
    encryption?.onToggle((on) => {
        for (const listener of listeners) {
            listener(on ? 'e2e' : 'public');
        }
    });
    const pipeline = new PhotoPipeline(pieces, config(fieldset), host, pipelineEnv(env));
    bindIntake(form, fieldset, pipeline, pieces.status, signal);
    gateFor(form).addPreparer(pipeline);
    addEventListener(
        'pagehide',
        () => {
            pipeline.close();
        },
        signal === null ? {} : { signal },
    );
    return pipeline;
}

async function showKeptThumbs(pipeline: PhotoPipeline, session: PhotoSessionClient, slots: readonly ProtectedSlot[]): Promise<void> {
    for (const { tile, photo } of pipeline.keptItems()) {
        const att = hexOf(photo.att);
        const slot = slots.find((item) => item.att === att);
        const name = slot?.variants.thumb !== undefined ? 'thumb' : 'display';
        const variant = photo.variants.find((item) => item.variant === VARIANT_BY_NAME[name]);
        const cap = slot?.variants[name]?.cap;
        if (variant === undefined || cap === undefined) {
            continue;
        }
        const fetched = await fetchBytes(`/e/${cap}`, 'ciphertext');
        if (fetched === null) {
            continue;
        }
        try {
            tile.showImage(await session.openKept(photo.att, variant, fetched.bytes), photo.contentType === 1 ? 'image/jpeg' : 'image/webp');
        } catch {
            tile.render('ready', 1, null);
        }
    }
}

export function bindEditPhotos(form: HTMLFormElement, edit: EditController, env: PhotoFormEnv, signal: AbortSignal | null = null): PhotoPipeline | null {
    const fieldset = query(form, 'fieldset[data-photos]', HTMLFieldSetElement);
    const pieces = fieldset === null ? null : parts(fieldset);
    if (fieldset === null || pieces === null || !usable(fieldset)) {
        return null;
    }
    const island = parsePhotoIsland(readIsland('doxland-photos', 262_144));
    const host: PipelineHost = { world: () => 'e2e', onWorld: () => undefined, seal: edit, changed: (fingerprint) => edit.markChanged(fingerprint) };
    const environment = pipelineEnv(env);
    const pipeline = new PhotoPipeline(pieces, config(fieldset), host, environment);
    const disabled = (on: boolean): void => {
        for (const control of fieldset.querySelectorAll('button, input')) {
            if (control instanceof HTMLButtonElement || control instanceof HTMLInputElement) {
                control.disabled = on;
            }
        }
    };
    disabled(true);
    edit.onOpened((base) => {
        if (island === null || island.world !== 'e2e' || island.manifest === null) {
            disabled(false);
            return;
        }
        const manifest = island.manifest;
        const session = environment.session();
        pipeline.attachSession(session);
        void session.start({ keys: base.keys, manifest, envelopeId: base.id }).then(
            (kept) => {
                const listed = new Set(kept.map((photo) => hexOf(photo.att)));
                const padding = island.slots.filter((slot) => !listed.has(slot.att)).map((slot) => hexBytes(slot.att));
                pipeline.adoptKept(kept, padding, { keys: base.keys, id: base.id, manifest });
                disabled(false);
                void showKeptThumbs(pipeline, session, island.slots);
            },
            () => {
                if (pieces.status !== null) {
                    pieces.status.textContent = t('photosUnreadable');
                }
            },
        );
    });
    bindIntake(form, fieldset, pipeline, pieces.status, signal);
    gateFor(form).addPreparer(pipeline);
    addEventListener(
        'pagehide',
        () => {
            pipeline.close();
        },
        signal === null ? {} : { signal },
    );
    return pipeline;
}
