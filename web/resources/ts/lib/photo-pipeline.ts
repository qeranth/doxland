import { el } from './dom';
import { failureOfTask } from './e2e-client';
import type { SealSource } from './e2e-form';
import type { WireKeys } from './e2e-protocol';
import { t, tn } from './i18n';
import { PhotoError, type MediaClient } from './media-client';
import { contentTypeOf, MEDIA_MAX_INPUT, ROLES } from './media-frame';
import { ALT_MAX_CHARS, slotCount, type VariantCode } from './photo-constants';
import type { WirePattern, WirePhoto } from './photo-protocol';
import type { PhotoSessionClient, SealedPhoto } from './photo-session-client';
import { flip } from '../motion/flip';
import { PhotoTile, type TileState } from './photo-tile';
import type { Preparer } from './submit-gate';
import { Upload, UploadError, type UploadDbVariant, type UploadEnvironment } from './uploader';

export const MAX_ACTIVE = 3;
const STAGGER_MS = 30;
export const DB_VARIANT: Readonly<Record<VariantCode, UploadDbVariant>> = { 0: 1, 3: 2, 1: 3, 2: 4 };
const UPLOAD_ORDER: readonly VariantCode[] = [1, 0, 3, 2];

export type World = 'e2e' | 'public';

export interface PipelineConfig {
    readonly max: number;
    readonly slotsLeft: number;
    readonly photosLeft: number;
    readonly publicOff: boolean;
}

export interface PipelineHost {
    world(): World;
    onWorld(listener: (world: World) => void): void;
    readonly seal: SealSource | null;
    readonly changed: (fingerprint: string) => void;
    readonly blocked?: (on: boolean) => void;
}

export interface PipelineEnv {
    readonly media: MediaClient;
    readonly session: () => PhotoSessionClient;
    readonly upload: UploadEnvironment;
    readonly bitmap: (blob: Blob) => Promise<ImageBitmap | null>;
    readonly random: (length: number) => Uint8Array;
}

export interface PipelineParts {
    readonly fieldset: HTMLFieldSetElement;
    readonly list: HTMLUListElement;
    readonly status: HTMLElement | null;
    readonly summary: HTMLElement | null;
    readonly alt: HTMLInputElement | null;
    readonly altLabel: HTMLElement | null;
}

interface Sent {
    readonly upload: Upload;
    id: string | null;
}

interface Item {
    readonly ref: number;
    readonly tile: PhotoTile;
    readonly blob: Blob | null;
    kept: WirePhoto | null;
    state: TileState;
    fraction: number;
    reason: string | null;
    alt: string;
    run: number;
    queued: boolean;
    controller: AbortController;
    sealed: SealedPhoto | null;
    sent: Map<VariantCode, Sent>;
    stripped: { readonly file: Uint8Array<ArrayBuffer>; readonly orientation: number } | null;
    publicSent: Sent | null;
}

interface Padding {
    readonly att: Uint8Array<ArrayBuffer>;
    readonly kept: boolean;
    envelopes: Map<VariantCode, ArrayBuffer>;
    sent: Map<VariantCode, Sent>;
    done: boolean;
    controller: AbortController;
}

export interface Attachment {
    readonly att_id?: string;
    readonly position: number;
    readonly uploads?: readonly string[];
    readonly upload?: string;
    readonly alt?: string;
}

export function hexOf(bytes: Uint8Array): string {
    return Array.from(bytes, (byte) => byte.toString(16).padStart(2, '0')).join('');
}

export function permutation(count: number, random: (length: number) => Uint8Array): number[] {
    const out = Array.from({ length: count }, (_, index) => index);
    for (let index = count - 1; index > 0; index -= 1) {
        const limit = Math.floor(0x1_0000_0000 / (index + 1)) * (index + 1);
        let value: number;
        do {
            const bytes = random(4);
            value = ((bytes[0] ?? 0) * 0x100_0000 + (bytes[1] ?? 0) * 0x1_0000 + (bytes[2] ?? 0) * 0x100 + (bytes[3] ?? 0)) >>> 0;
        } while (value >= limit);
        const swap = value % (index + 1);
        [out[index], out[swap]] = [out[swap] ?? 0, out[index] ?? 0];
    }
    return out;
}

function reasonText(failure: string): string {
    switch (failure) {
        case 'format':
            return t('photosErrorFormat');
        case 'too_large':
            return t('photosErrorTooLarge');
        case 'pixels':
            return t('photosErrorPixels');
        case 'decode':
            return t('photosErrorDecode');
        case 'photo_limit':
            return t('photosErrorLimit');
        case 'slot_count':
            return t('photosErrorSlots');
        case 'upload_mode':
            return t('photosErrorMode');
        case 'media_suspended':
            return t('photosErrorSuspended');
        case 'photo_storage_full':
            return t('photosErrorStorage');
        case 'photo_unavailable':
            return t('photosErrorUnavailable');
        case 'expired':
        case 'upload_expired':
            return t('photosErrorExpired');
        case 'network':
            return t('photosErrorNetwork');
        default:
            return t('photosErrorWorker');
    }
}

function failureCode(error: unknown): string {
    if (error instanceof PhotoError) {
        return error.failure;
    }
    if (error instanceof UploadError) {
        return error.code ?? error.failure;
    }
    const task = failureOfTask(error);
    return task === null ? 'cancelled' : task.field === 'photo' ? 'format' : 'worker';
}

export class PhotoPipeline implements Preparer {
    readonly order = 20;
    private readonly items: Item[] = [];
    private padding: Padding[] = [];
    private keptPadding: Padding[] = [];
    private session: PhotoSessionClient | null = null;
    private nextRef = 1;
    private entering = 0;
    private active = 0;
    private focused: Item | null = null;
    private worldNow: World;
    private itemsWorld: World;
    private prepared: { readonly key: string; readonly attachments: string; readonly manifest: string | null } | null = null;
    private applied = false;
    private settling: Promise<void> = Promise.resolve();
    private hadPhotos = false;
    private editBase: { readonly keys: WireKeys; readonly id: string; readonly manifest: string } | null = null;
    private runs = 0;
    private readonly waiters: (() => void)[] = [];

    constructor(
        private readonly parts: PipelineParts,
        private readonly config: PipelineConfig,
        private readonly host: PipelineHost,
        private readonly env: PipelineEnv,
    ) {
        this.worldNow = host.world();
        this.itemsWorld = this.worldNow;
        host.onWorld((world) => {
            this.switchWorld(world);
        });
        parts.alt?.addEventListener('input', () => {
            const item = this.focused;
            if (item !== null && parts.alt !== null) {
                item.alt = [...parts.alt.value].slice(0, ALT_MAX_CHARS).join('');
                this.touch();
            }
        });
        this.summarise();
    }

    get count(): number {
        return this.items.length;
    }

    world(): World {
        return this.worldNow;
    }

    adoptKept(photos: readonly WirePhoto[], padding: readonly Uint8Array<ArrayBuffer>[], base: { readonly keys: WireKeys; readonly id: string; readonly manifest: string }): void {
        this.editBase = base;
        this.hadPhotos = photos.length + padding.length > 0;
        this.keptPadding = padding.map((att) => ({ att, kept: true, envelopes: new Map(), sent: new Map(), done: true, controller: new AbortController() }));
        for (const photo of photos) {
            const item = this.createItem(null);
            item.kept = photo;
            item.alt = photo.alt;
            this.setState(item, 'ready', 1, null);
        }
        this.relabel();
        this.summarise();
    }

    keptItems(): readonly { readonly tile: PhotoTile; readonly photo: WirePhoto }[] {
        return this.items.flatMap((item) => (item.kept === null ? [] : [{ tile: item.tile, photo: item.kept }]));
    }

    private sessionClient(): PhotoSessionClient {
        if (this.session === null) {
            this.session = this.env.session();
            void this.session.start(this.editBase === null ? null : { keys: this.editBase.keys, manifest: this.editBase.manifest, envelopeId: this.editBase.id }).catch(() => undefined);
        }
        return this.session;
    }

    attachSession(session: PhotoSessionClient): void {
        this.session = session;
    }

    remaining(): number {
        const current = this.items.length;
        const fresh = this.items.filter((item) => item.kept === null).length;
        if (this.worldNow === 'public') {
            return Math.max(0, Math.min(this.config.max - current, this.config.photosLeft - fresh));
        }
        const keptSlots = current - fresh + this.keptPadding.length;
        let fit = 0;
        for (let extra = 1; current + extra <= this.config.max; extra += 1) {
            if (slotCount(current + extra, this.config.max) - keptSlots > this.config.slotsLeft) {
                break;
            }
            fit = extra;
        }
        return fit;
    }

    publicBlocked(): boolean {
        return this.worldNow === 'public' && this.config.publicOff;
    }

    add(files: readonly Blob[]): void {
        if (this.publicBlocked()) {
            this.host.blocked?.(true);
            return;
        }
        const accepted = files.filter((file) => file.size > 0);
        const room = this.remaining();
        if (accepted.length > room) {
            this.say(t('photosTooMany', { count: room }));
        }
        for (const file of accepted.slice(0, room)) {
            const item = this.createItem(file);
            this.schedule(item);
        }
        const first = this.items[0];
        if (this.focused === null && first !== undefined) {
            this.focus(first);
        }
        this.relabel();
        this.touch();
    }

    private createItem(blob: Blob | null): Item {
        const ref = this.nextRef;
        this.nextRef += 1;
        const holder: { item: Item | null } = { item: null };
        const tile = new PhotoTile({
            left: () => holder.item !== null && this.move(holder.item, -1),
            right: () => holder.item !== null && this.move(holder.item, 1),
            retry: () => holder.item !== null && this.retry(holder.item),
            remove: () => holder.item !== null && this.remove(holder.item),
            focus: () => holder.item !== null && this.focus(holder.item),
        });
        const item: Item = { ref, tile, blob, kept: null, state: 'preparing', fraction: 0, reason: null, alt: '', run: 0, queued: false, controller: new AbortController(), sealed: null, sent: new Map(), stripped: null, publicSent: null };
        holder.item = item;
        this.items.push(item);
        this.parts.list.append(tile.node);
        tile.enter(this.entering * STAGGER_MS);
        this.entering = Math.min(this.entering + 1, 7);
        if (this.entering === 1) {
            queueMicrotask(() => {
                this.entering = 0;
            });
        }
        return item;
    }

    private setState(item: Item, state: TileState, fraction: number, reason: string | null): void {
        item.state = state;
        item.fraction = fraction;
        item.reason = reason;
        item.tile.render(state, fraction, reason === null ? null : reasonText(reason));
        if (state === 'ready' || state === 'failed') {
            this.wake();
        }
    }

    private schedule(item: Item): void {
        if (this.active >= MAX_ACTIVE) {
            item.queued = true;
            return;
        }
        item.queued = false;
        this.active += 1;
        this.runs += 1;
        const run = this.runs;
        item.run = run;
        void this.process(item, run).finally(() => {
            this.active -= 1;
            const next = this.items.find((candidate) => candidate.queued);
            if (next !== undefined) {
                this.schedule(next);
            }
            this.settle();
            this.summarise();
        });
    }

    private alive(item: Item, run: number): boolean {
        return item.run === run && this.items.includes(item) && !item.controller.signal.aborted;
    }

    private async process(item: Item, run: number): Promise<void> {
        const blob = item.blob;
        if (blob === null) {
            return;
        }
        const signal = item.controller.signal;
        try {
            if (blob.size > MEDIA_MAX_INPUT) {
                throw new PhotoError('too_large');
            }
            this.setState(item, 'preparing', 0.05, null);
            const bytes = new Uint8Array(await blob.arrayBuffer());
            await this.env.media.probe(bytes, signal);
            if (!this.alive(item, run)) {
                return;
            }
            void this.env.bitmap(blob).then((bitmap) => {
                if (bitmap !== null) {
                    item.tile.drawBitmap(bitmap);
                }
            });
            this.setState(item, 'preparing', 0.3, null);
            if (this.worldNow === 'e2e') {
                await this.processProtected(item, run, bytes, signal);
            } else {
                await this.processPublic(item, run, bytes, signal);
            }
            bytes.fill(0);
        } catch (error) {
            if (!this.alive(item, run)) {
                return;
            }
            const code = failureCode(error);
            if (code === 'cancelled') {
                return;
            }
            this.setState(item, 'failed', item.fraction, code);
            this.say(t('photosStateFailed', { reason: reasonText(code) }));
        }
    }

    private async processProtected(item: Item, run: number, bytes: Uint8Array, signal: AbortSignal): Promise<void> {
        if (item.sealed === null) {
            const transcoded = await this.env.media.transcode(bytes, ROLES.protectedPaste, 0, signal);
            if (!this.alive(item, run)) {
                return;
            }
            const preview = transcoded.variants.find((variant) => variant.variant === 0) ?? transcoded.variants.find((variant) => variant.variant === 1);
            if (preview !== undefined) {
                item.tile.showImage(preview.bytes.slice().buffer, contentTypeOf(transcoded.contentType));
            }
            this.setState(item, 'encrypting', 0.6, null);
            const sealed = await this.sessionClient().seal({
                contentType: transcoded.contentType,
                width: transcoded.width,
                height: transcoded.height,
                variants: transcoded.variants.map((variant) => ({ variant: variant.variant, width: variant.width, height: variant.height, bytes: variant.bytes.buffer })),
            });
            if (!this.alive(item, run)) {
                return;
            }
            item.sealed = sealed;
            this.settle();
        }
        await this.uploadSealed(item, run);
    }

    private async uploadSealed(item: Item, run: number): Promise<void> {
        const sealed = item.sealed;
        if (sealed === null) {
            return;
        }
        const att = hexOf(sealed.photo.att);
        const order = UPLOAD_ORDER.filter((variant) => sealed.envelopes.has(variant));
        const total = order.reduce<number>((sum, variant) => sum + (sealed.envelopes.get(variant)?.byteLength ?? 0), 0);
        let before = 0;
        this.setState(item, 'uploading', 0, null);
        for (const variant of order) {
            const envelope = sealed.envelopes.get(variant);
            if (envelope === undefined) {
                continue;
            }
            const done = item.sent.get(variant);
            if (done?.id !== null && done !== undefined) {
                before += envelope.byteLength;
                continue;
            }
            const offset = before;
            const upload = new Upload({ purpose: 'paste_photo', mode: 'e2e', bytes: new Uint8Array(envelope), att, variant: DB_VARIANT[variant] }, this.env.upload, (progress) => {
                if (this.alive(item, run)) {
                    this.setState(item, 'uploading', total === 0 ? 1 : (offset + progress.sent) / total, null);
                }
            });
            const entry: Sent = { upload, id: null };
            item.sent.set(variant, entry);
            entry.id = await upload.run();
            if (!this.alive(item, run)) {
                return;
            }
            before += envelope.byteLength;
        }
        this.setState(item, 'ready', 1, null);
    }

    private async processPublic(item: Item, run: number, bytes: Uint8Array, signal: AbortSignal): Promise<void> {
        if (item.stripped === null) {
            const stripped = await this.env.media.strip(bytes, signal);
            if (!this.alive(item, run)) {
                return;
            }
            item.stripped = { file: stripped.file, orientation: stripped.orientation };
        }
        if (item.publicSent?.id !== null && item.publicSent !== null) {
            this.setState(item, 'ready', 1, null);
            return;
        }
        const stripped = item.stripped;
        const upload = new Upload({ purpose: 'paste_photo', mode: 'public', bytes: stripped.file, orientation: stripped.orientation }, this.env.upload, (progress) => {
            if (this.alive(item, run)) {
                this.setState(item, 'uploading', progress.total === 0 ? 1 : progress.sent / progress.total, null);
            }
        });
        item.publicSent = { upload, id: null };
        this.setState(item, 'uploading', 0, null);
        item.publicSent.id = await upload.run();
        if (this.alive(item, run)) {
            this.setState(item, 'ready', 1, null);
        }
    }

    private retry(item: Item): void {
        if (item.state !== 'failed') {
            return;
        }
        item.controller = new AbortController();
        this.setState(item, 'preparing', 0, null);
        this.schedule(item);
    }

    private discardSent(item: Item): void {
        item.controller.abort();
        for (const sent of item.sent.values()) {
            void sent.upload.discard();
        }
        item.sent = new Map();
        if (item.publicSent !== null) {
            void item.publicSent.upload.discard();
            item.publicSent = null;
        }
    }

    private remove(item: Item): void {
        const index = this.items.indexOf(item);
        if (index === -1) {
            return;
        }
        this.discardSent(item);
        this.items.splice(index, 1);
        const others = this.items.map((other) => other.tile.node);
        void item.tile.leave().then(() => {
            void flip(others, () => {
                item.tile.destroy();
            });
        });
        if (this.focused === item) {
            this.focused = null;
            this.showAlt();
        }
        const next = this.items[Math.min(index, this.items.length - 1)];
        next?.tile.focus();
        this.relabel();
        this.touch();
        this.settle();
        this.summarise();
        this.wake();
    }

    private move(item: Item, step: -1 | 1): void {
        const index = this.items.indexOf(item);
        const target = index + step;
        if (index === -1 || target < 0 || target >= this.items.length) {
            return;
        }
        const other = this.items[target];
        if (other === undefined) {
            return;
        }
        this.items[target] = item;
        this.items[index] = other;
        void flip([item.tile.node, other.tile.node], () => {
            if (step < 0) {
                other.tile.node.before(item.tile.node);
            } else {
                other.tile.node.after(item.tile.node);
            }
        });
        item.tile.focus();
        this.relabel();
        this.touch();
    }

    private focus(item: Item): void {
        if (this.focused === item) {
            return;
        }
        this.focused?.tile.current(false);
        this.focused = item;
        item.tile.current(true);
        this.showAlt();
    }

    private showAlt(): void {
        const input = this.parts.alt;
        if (input === null) {
            return;
        }
        const item = this.focused;
        input.disabled = item === null;
        input.value = item?.alt ?? '';
        if (this.parts.altLabel !== null) {
            this.parts.altLabel.textContent = item === null ? t('photosDescribe', { n: 1 }) : t('photosDescribe', { n: this.items.indexOf(item) + 1 });
        }
    }

    private relabel(): void {
        this.items.forEach((item, index) => {
            item.tile.label(index, this.items.length);
        });
        this.parts.fieldset.dataset['count'] = String(this.items.length);
    }

    private switchWorld(world: World): void {
        if (world === this.worldNow) {
            return;
        }
        this.worldNow = world;
        if (this.publicBlocked()) {
            this.host.blocked?.(this.items.length > 0);
            this.summarise();
            return;
        }
        this.host.blocked?.(false);
        if (world === this.itemsWorld) {
            this.summarise();
            return;
        }
        this.itemsWorld = world;
        for (const item of this.items) {
            if (item.kept !== null) {
                continue;
            }
            this.discardSent(item);
            item.sealed = null;
            item.stripped = null;
            item.controller = new AbortController();
            item.queued = false;
            this.setState(item, 'preparing', 0, null);
        }
        this.dropPadding(this.padding.length);
        for (const item of this.items.filter((candidate) => candidate.kept === null)) {
            this.schedule(item);
        }
        this.touch();
        this.summarise();
    }

    private dropPadding(count: number): void {
        const dropped = this.padding.splice(this.padding.length - count, count);
        for (const slot of dropped) {
            slot.controller.abort();
            for (const sent of slot.sent.values()) {
                void sent.upload.discard();
            }
        }
    }

    private realSealed(): WirePhoto[] {
        return this.items.flatMap((item) => (item.kept !== null ? [item.kept] : item.sealed !== null ? [item.sealed.photo] : []));
    }

    private settle(): void {
        this.settling = this.settling.then(() => this.settleNow()).catch(() => undefined);
    }

    private async settleNow(): Promise<void> {
        if (this.worldNow !== 'e2e' || this.items.some((item) => item.kept === null && item.sealed === null && item.state !== 'failed')) {
            return;
        }
        const photos = this.realSealed();
        const n = photos.length;
        const wanted = n === 0 ? 0 : slotCount(n, this.config.max) - n;
        const keptUsed = Math.min(this.keptPadding.length, wanted);
        const freshWanted = wanted - keptUsed;
        if (this.padding.length > freshWanted) {
            this.dropPadding(this.padding.length - freshWanted);
        }
        while (this.padding.length < freshWanted && this.worldNow === 'e2e') {
            const source = photos[(keptUsed + this.padding.length) % n];
            if (source === undefined) {
                return;
            }
            const pattern: WirePattern[] = source.variants.map((variant) => ({ variant: variant.variant, bodyLen: variant.bodyLen }));
            const padded = await this.sessionClient().pad(pattern);
            const slot: Padding = { att: padded.att, kept: false, envelopes: new Map(padded.envelopes), sent: new Map(), done: false, controller: new AbortController() };
            this.padding.push(slot);
            void this.uploadPadding(slot);
        }
        this.wake();
    }

    private async uploadPadding(slot: Padding): Promise<void> {
        const att = hexOf(slot.att);
        try {
            for (const variant of UPLOAD_ORDER) {
                const envelope = slot.envelopes.get(variant);
                if (envelope === undefined || slot.controller.signal.aborted) {
                    continue;
                }
                const upload = new Upload({ purpose: 'paste_photo', mode: 'e2e', bytes: new Uint8Array(envelope), att, variant: DB_VARIANT[variant] }, this.env.upload);
                const sent: Sent = { upload, id: null };
                slot.sent.set(variant, sent);
                sent.id = await upload.run();
            }
            slot.envelopes = new Map();
            slot.done = !slot.controller.signal.aborted;
        } catch {
            if (this.padding.includes(slot)) {
                this.padding.splice(this.padding.indexOf(slot), 1);
                this.settle();
            }
        }
        this.wake();
    }

    private wake(): void {
        for (const waiter of this.waiters.splice(0)) {
            waiter();
        }
        this.summarise();
    }

    private pendingCount(): number {
        return this.items.filter((item) => item.state !== 'ready' && item.state !== 'failed').length + (this.worldNow === 'e2e' ? this.padding.filter((slot) => !slot.done).length : 0);
    }

    private async waitForAll(): Promise<boolean> {
        for (;;) {
            if (this.items.some((item) => item.state === 'failed')) {
                return false;
            }
            const pending = this.pendingCount();
            if (pending === 0) {
                await this.settling;
                if (this.pendingCount() > 0) {
                    continue;
                }
                if (this.paddingSettled()) {
                    return true;
                }
                this.settle();
                await this.settling;
                if (this.pendingCount() === 0 && !this.paddingSettled()) {
                    return false;
                }
                continue;
            }
            this.say(t('photosWaitingSubmit', { count: this.items.filter((item) => item.state !== 'ready').length || pending }));
            await new Promise<void>((resolve) => {
                this.waiters.push(resolve);
            });
        }
    }

    private paddingSettled(): boolean {
        if (this.worldNow !== 'e2e') {
            return true;
        }
        const n = this.realSealed().length;
        const wanted = n === 0 ? 0 : slotCount(n, this.config.max) - n;
        return this.padding.length + Math.min(this.keptPadding.length, wanted) === wanted && this.padding.every((slot) => slot.done);
    }

    private touch(): void {
        this.prepared = null;
        this.host.changed(this.fingerprint());
    }

    private fingerprint(): string {
        if (this.items.length === 0 && !this.hadPhotos) {
            return '';
        }
        return JSON.stringify([this.worldNow, this.items.map((item) => [item.ref, item.alt])]);
    }

    private say(text: string): void {
        if (this.parts.status !== null) {
            this.parts.status.textContent = text;
        }
    }

    private summarise(): void {
        const summary = this.parts.summary;
        if (summary === null) {
            return;
        }
        const line = this.worldNow === 'e2e' ? t('photosSummaryProtected', { count: this.items.length, max: this.config.max }) : t('photosSummaryPublic', { count: this.items.length, max: this.config.max });
        summary.textContent = `${line} \u00b7 ${tn('photosAllowance', this.remaining())}`;
    }

    ready(): boolean {
        return !(this.publicBlocked() && this.items.length > 0) && this.applied && this.prepared !== null && this.prepared.key === this.preparedKey();
    }

    private preparedKey(): string {
        return JSON.stringify([this.fingerprint(), this.host.seal?.sealedRevision()?.id ?? null]);
    }

    async prepare(): Promise<boolean> {
        if (this.publicBlocked() && this.items.length > 0) {
            this.host.blocked?.(true);
            return false;
        }
        if (this.items.length === 0 && !this.hadPhotos) {
            this.prepared = { key: this.preparedKey(), attachments: '', manifest: null };
            return true;
        }
        if (!(await this.waitForAll())) {
            const failed = this.items.find((item) => item.state === 'failed');
            this.say(t('photosFixFailed'));
            failed?.tile.focus();
            return false;
        }
        const slots: { readonly attachment: (position: number) => Attachment }[] = [];
        let manifest: string | null = null;
        if (this.worldNow === 'e2e') {
            const photos = this.items.map((item) => ({ item, photo: item.kept ?? item.sealed?.photo ?? null }));
            if (photos.length > 0) {
                const seal = this.host.seal?.sealedRevision() ?? null;
                if (seal === null) {
                    this.say(t('e2eSealFailed'));
                    return false;
                }
                try {
                    manifest = await this.sessionClient().finish(
                        seal.keys,
                        seal.id,
                        photos.flatMap(({ item, photo }) => (photo === null ? [] : [{ att: photo.att, alt: item.alt.trim() }])),
                        this.config.max,
                    );
                } catch (error) {
                    const failure = failureOfTask(error);
                    this.say(failure?.field === 'manifest' ? t('photosErrorAlt') : t('e2eSealFailed'));
                    return false;
                }
            }
            for (const { item, photo } of photos) {
                if (photo === null) {
                    return false;
                }
                const att = hexOf(photo.att);
                if (item.kept !== null) {
                    slots.push({ attachment: (position) => ({ att_id: att, position }) });
                } else {
                    const uploads = [...item.sent.values()].map((sent) => sent.id).filter((id): id is string => id !== null);
                    slots.push({ attachment: (position) => ({ att_id: att, position, uploads }) });
                }
            }
            const n = photos.length;
            const wanted = n === 0 ? 0 : slotCount(n, this.config.max) - n;
            for (const kept of this.keptPadding.slice(0, Math.min(this.keptPadding.length, wanted))) {
                const att = hexOf(kept.att);
                slots.push({ attachment: (position) => ({ att_id: att, position }) });
            }
            for (const slot of this.padding) {
                const att = hexOf(slot.att);
                const uploads = [...slot.sent.values()].map((sent) => sent.id).filter((id): id is string => id !== null);
                slots.push({ attachment: (position) => ({ att_id: att, position, uploads }) });
            }
        } else {
            for (const item of this.items) {
                const upload = item.publicSent?.id ?? null;
                if (upload === null) {
                    return false;
                }
                const alt = item.alt.trim();
                slots.push({ attachment: (position) => ({ position, upload, ...(alt === '' ? {} : { alt }) }) });
            }
        }
        const positions = this.worldNow === 'e2e' ? permutation(slots.length, this.env.random) : slots.map((_, index) => index);
        const attachments = slots.map((slot, index) => slot.attachment(positions[index] ?? index));
        this.prepared = { key: this.preparedKey(), attachments: JSON.stringify(attachments), manifest };
        return true;
    }

    apply(): boolean {
        const form = this.parts.fieldset.form;
        if (form === null || this.prepared === null || this.prepared.key !== this.preparedKey()) {
            return this.items.length === 0 && !this.hadPhotos;
        }
        form.querySelector('[data-photo-fields]')?.remove();
        if (this.prepared.attachments === '') {
            this.applied = true;
            return true;
        }
        const fields = [el('input', { attrs: { type: 'hidden', name: 'attachments', value: this.prepared.attachments } })];
        if (this.prepared.manifest !== null) {
            fields.push(el('input', { attrs: { type: 'hidden', name: 'manifest', value: this.prepared.manifest } }));
        }
        const box = el('div', { attrs: { 'data-photo-fields': '' } }, fields);
        box.hidden = true;
        form.append(box);
        this.applied = true;
        return true;
    }

    reset(): void {
        this.parts.fieldset.form?.querySelector('[data-photo-fields]')?.remove();
        this.applied = false;
        this.prepared = null;
    }

    close(): void {
        this.session?.close();
        for (const item of this.items) {
            item.controller.abort();
            item.tile.release();
        }
    }
}
