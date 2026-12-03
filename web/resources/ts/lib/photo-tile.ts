import { layer } from '../motion/ink';
import { popIn, popOut } from '../motion/pop';
import { stopAll } from '../motion/run';
import { el, localImage } from './dom';
import { bracketed, t } from './i18n';

export type TileState = 'preparing' | 'encrypting' | 'uploading' | 'ready' | 'waiting' | 'failed';

export interface TileActions {
    readonly left: () => void;
    readonly right: () => void;
    readonly retry: () => void;
    readonly remove: () => void;
    readonly focus: () => void;
}

const BAR_CELLS = 10;
const PREVIEW_PX = 208;
const READY_HOLD_MS = 420;

export function asciiBar(fraction: number): string {
    const filled = Math.max(0, Math.min(BAR_CELLS, Math.round(fraction * BAR_CELLS)));
    return `[${'#'.repeat(filled)}${'-'.repeat(BAR_CELLS - filled)}]`;
}

export function percent(fraction: number): number {
    return Math.max(0, Math.min(100, Math.floor(fraction * 100)));
}

function action(label: string, name: string, run: () => void): HTMLButtonElement {
    const button = el('button', { className: 'linkish', text: bracketed(label), attrs: { type: 'button', 'aria-label': name } });
    button.addEventListener('click', (event) => {
        event.preventDefault();
        run();
    });
    return button;
}

export class PhotoTile {
    readonly node: HTMLLIElement;
    private readonly box: HTMLDivElement;
    private readonly stateText: HTMLSpanElement;
    private readonly bar: HTMLSpanElement;
    private readonly left: HTMLButtonElement;
    private readonly right: HTMLButtonElement;
    private readonly retry: HTMLButtonElement;
    private readonly remove: HTMLButtonElement;
    private objectUrl: string | null = null;

    constructor(actions: TileActions) {
        this.box = el('div', { className: 'ph-tile-box' });
        this.stateText = el('span', { className: 'ph-tile-state' });
        this.bar = el('span', { className: 'ph-bar', attrs: { role: 'progressbar', 'aria-valuemin': '0', 'aria-valuemax': '100', 'aria-valuenow': '0' } });
        this.left = action('<-', '', actions.left);
        this.right = action('->', '', actions.right);
        this.left.dataset['move'] = 'left';
        this.right.dataset['move'] = 'right';
        this.retry = action(t('photosRetry'), t('photosRetry'), actions.retry);
        this.remove = action('x', '', actions.remove);
        this.retry.dataset['act'] = 'retry';
        this.remove.dataset['act'] = 'remove';
        this.node = el('li', { className: 'ph-tile', attrs: { tabindex: '0' } }, [this.box, this.stateText, this.bar, el('span', { className: 'ph-tile-acts' }, [this.left, this.right, this.retry, this.remove])]);
        this.node.addEventListener('focusin', actions.focus);
        this.node.addEventListener('keydown', (event) => {
            if (!event.altKey || event.target !== this.node) {
                return;
            }
            const rtl = getComputedStyle(this.node).direction === 'rtl';
            if (event.key === 'ArrowLeft' || event.key === 'ArrowRight') {
                event.preventDefault();
                ((event.key === 'ArrowLeft') !== rtl ? actions.left : actions.right)();
            }
        });
        this.render('preparing', 0, null);
    }

    label(index: number, count: number): void {
        const n = index + 1;
        this.node.setAttribute('aria-label', t('photosAltDefault', { n, count }));
        this.left.setAttribute('aria-label', t('photosLeft', { n }));
        this.right.setAttribute('aria-label', t('photosRight', { n }));
        this.remove.setAttribute('aria-label', t('photosRemove', { n }));
        this.left.disabled = index === 0;
        this.right.disabled = index === count - 1;
    }

    enter(delay: number): void {
        if (delay <= 0) {
            popIn(this.node);
            return;
        }
        this.node.style.setProperty('opacity', '0');
        setTimeout(() => {
            this.node.style.removeProperty('opacity');
            popIn(this.node);
        }, delay);
    }

    async leave(): Promise<void> {
        await popOut(this.node).finished;
        stopAll(this.node);
    }

    render(state: TileState, fraction: number, reason: string | null): void {
        const before = this.node.dataset['state'];
        this.node.dataset['state'] = state;
        if (before !== state && before !== undefined) {
            this.signal(state);
        }
        const value = percent(fraction);
        switch (state) {
            case 'preparing':
                this.stateText.textContent = t('photosStatePreparing', { n: value });
                break;
            case 'encrypting':
                this.stateText.textContent = t('photosStateEncrypting');
                break;
            case 'uploading':
                this.stateText.textContent = t('photosStateUploading', { n: value });
                break;
            case 'ready':
                this.stateText.textContent = t('photosStateReady');
                break;
            case 'waiting':
                this.stateText.textContent = t('photosStateWaiting');
                break;
            case 'failed':
                this.stateText.textContent = t('photosStateFailed', { reason: reason ?? '' });
                break;
        }
        const busy = state === 'preparing' || state === 'uploading';
        this.bar.hidden = !busy;
        this.bar.textContent = busy ? asciiBar(fraction) : '';
        this.bar.setAttribute('aria-valuenow', String(value));
        const retrying = state === 'failed';
        if (retrying && this.retry.hidden) {
            this.retry.hidden = false;
            popIn(this.retry);
        } else {
            this.retry.hidden = !retrying;
        }
    }

    private signal(state: TileState): void {
        if (state === 'ready') {
            layer(this.node, 'success', true);
            setTimeout(() => {
                layer(this.node, 'success', false);
            }, READY_HOLD_MS);
            layer(this.node, 'danger', false);
            return;
        }
        layer(this.node, 'danger', state === 'failed');
    }

    drawBitmap(bitmap: ImageBitmap): void {
        if (this.objectUrl !== null) {
            bitmap.close();
            return;
        }
        const canvas = el('canvas', { className: 'ph-tile-img', attrs: { width: String(PREVIEW_PX), height: String(PREVIEW_PX), 'aria-hidden': 'true' } });
        const context = canvas.getContext('2d');
        if (context !== null) {
            const scale = Math.max(PREVIEW_PX / bitmap.width, PREVIEW_PX / bitmap.height);
            const width = bitmap.width * scale;
            const height = bitmap.height * scale;
            context.drawImage(bitmap, (PREVIEW_PX - width) / 2, (PREVIEW_PX - height) / 2, width, height);
        }
        bitmap.close();
        this.box.replaceChildren(canvas);
    }

    showImage(bytes: ArrayBuffer, type: 'image/jpeg' | 'image/webp'): void {
        this.release();
        this.objectUrl = URL.createObjectURL(new Blob([bytes], { type }));
        this.box.replaceChildren(localImage(this.objectUrl, { className: 'ph-tile-img', attrs: { alt: '', decoding: 'async' } }));
    }

    focus(): void {
        this.node.focus();
    }

    current(on: boolean): void {
        if (on) {
            this.node.setAttribute('aria-current', 'true');
        } else {
            this.node.removeAttribute('aria-current');
        }
    }

    release(): void {
        if (this.objectUrl !== null) {
            URL.revokeObjectURL(this.objectUrl);
            this.objectUrl = null;
        }
    }

    destroy(): void {
        this.release();
        this.node.remove();
    }
}
