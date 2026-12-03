import { tokens } from '../motion/ease';
import { fadeFrom, layer, look } from '../motion/ink';
import { play, reducedMotion } from '../motion/run';
import { reveal } from './reveal';

const ERRORS = '.field-error, .error-summary, #form-errors';
const CARD = 'label.card, fieldset.who label';
const boundDocuments = new WeakSet<Document>();
const lastChecked = new Map<string, HTMLInputElement>();

export interface HeldErrors {
    readonly nodes: readonly HTMLElement[];
    readonly summary: HTMLElement | null;
}

export function holdErrors(root: HTMLElement): HeldErrors {
    const nodes = Array.from(root.querySelectorAll(ERRORS)).filter((node): node is HTMLElement => node instanceof HTMLElement && !node.hidden && node.textContent.trim() !== '');
    if (reducedMotion()) {
        return { nodes: [], summary: null };
    }
    for (const node of nodes) {
        node.hidden = true;
    }
    const summary = nodes.find((node) => node.matches('.error-summary, #form-errors')) ?? null;
    return { nodes, summary };
}

function fieldOf(error: HTMLElement): HTMLElement | null {
    const id = error.id;
    const doc = error.ownerDocument;
    const control = id === '' ? null : doc.querySelector(`[aria-describedby~="${CSS.escape(id)}"]`);
    const host = control?.closest('.field, .row, fieldset') ?? error.closest('.field, .row');
    return host instanceof HTMLElement ? host : null;
}

export function releaseErrors(held: HeldErrors, delay: number, focus: (node: HTMLElement) => void): void {
    if (held.nodes.length === 0) {
        return;
    }
    const all = tokens();
    held.nodes.forEach((node, index) => {
        setTimeout(
            () => {
                if (!node.isConnected) {
                    return;
                }
                reveal(node);
                const field = node.matches('.field-error') ? fieldOf(node) : null;
                if (field !== null) {
                    layer(field, 'danger', true);
                }
                if (node === held.summary) {
                    focus(node);
                }
            },
            delay + Math.min(index, 7) * all.stagger,
        );
    });
}

function cardOf(input: HTMLInputElement): HTMLElement | null {
    const card = input.closest(CARD);
    return card instanceof HTMLElement ? card : null;
}

export function bindCards(doc: Document): void {
    if (boundDocuments.has(doc)) {
        return;
    }
    boundDocuments.add(doc);
    const remember = (input: HTMLInputElement): void => {
        if (input.checked && input.name !== '') {
            lastChecked.set(input.name, input);
        }
    };
    doc.addEventListener(
        'focusin',
        (event) => {
            const target = event.target;
            if (target instanceof HTMLInputElement && target.type === 'radio' && cardOf(target) !== null) {
                for (const other of Array.from(doc.querySelectorAll(`input[type="radio"][name="${CSS.escape(target.name)}"]`))) {
                    if (other instanceof HTMLInputElement) {
                        remember(other);
                    }
                }
            }
        },
        true,
    );
    doc.addEventListener('pointerdown', (event) => {
        const card = event.target instanceof Element ? event.target.closest(CARD) : null;
        const input = card?.querySelector('input[type="radio"]');
        if (input instanceof HTMLInputElement && input.name !== '') {
            for (const other of Array.from(doc.querySelectorAll(`input[type="radio"][name="${CSS.escape(input.name)}"]`))) {
                if (other instanceof HTMLInputElement) {
                    remember(other);
                }
            }
        }
    });
    doc.addEventListener('change', (event) => {
        const input = event.target;
        if (!(input instanceof HTMLInputElement) || input.type !== 'radio' || !input.checked) {
            return;
        }
        const card = cardOf(input);
        const previous = lastChecked.get(input.name) ?? null;
        lastChecked.set(input.name, input);
        if (card === null || previous === input) {
            return;
        }
        const oldCard = previous === null || !previous.isConnected ? null : cardOf(previous);
        const selected = look(card);
        const unselected = oldCard === null ? null : look(oldCard);
        if (unselected !== null) {
            fadeFrom(card, unselected);
        }
        if (oldCard !== null) {
            fadeFrom(oldCard, selected);
        }
        if (!reducedMotion()) {
            const all = tokens();
            play(input, 'transform', [{ scale: '0.6' }, { scale: '1' }], { duration: 160, easing: all.navEase });
        }
    });
}
