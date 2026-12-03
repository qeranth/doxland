import { renderBanner, type BannerResult } from './banner-fonts';
import { clipboardAvailable } from './clipboard';
import { queryAll } from './dom';
import { BANNER_KEY, insertAtTop } from './handover';
import { t } from './i18n';
import { toast } from './toast';

const SELECTOR = /^#[A-Za-z][A-Za-z0-9_-]{0,63}$/;

function session(): Storage | null {
    try {
        return typeof sessionStorage === 'object' ? sessionStorage : null;
    } catch {
        return null;
    }
}

function byId<T extends Element>(doc: Document, selector: string | undefined, kind: abstract new () => T): T | null {
    if (selector === undefined || !SELECTOR.test(selector)) {
        return null;
    }
    const node = doc.getElementById(selector.slice(1));
    return node instanceof kind ? node : null;
}

function chosenFont(root: ParentNode | null): string {
    const checked = root?.querySelector('input[type=radio][name=banner_font]:checked');
    return checked instanceof HTMLInputElement ? checked.value : 'block';
}

export function problemText(result: BannerResult): string {
    switch (result.kind) {
        case 'too_long':
            return t('bannerTooLong');
        case 'too_wide':
            return t('bannerTooWide');
        default:
            return '';
    }
}

function bindTool(root: HTMLElement, navigate: (path: string) => void): void {
    const words = root.querySelector('input[data-banner-words]');
    const preview = root.querySelector('pre[data-banner-preview]');
    const status = root.querySelector('[data-banner-status]');
    if (!(words instanceof HTMLInputElement) || !(preview instanceof HTMLElement)) {
        return;
    }
    let current = '';
    const render = (): void => {
        const result = renderBanner(words.value, chosenFont(root));
        current = result.kind === 'ok' ? result.text : '';
        preview.textContent = current;
        if (status instanceof HTMLElement) {
            status.textContent = problemText(result);
        }
        words.setAttribute('aria-invalid', result.kind === 'too_long' || result.kind === 'too_wide' ? 'true' : 'false');
    };
    words.addEventListener('input', render);
    root.addEventListener('change', render);
    const copy = root.querySelector('button[data-banner-copy]');
    if (copy instanceof HTMLButtonElement) {
        copy.hidden = !clipboardAvailable();
        copy.addEventListener('click', (event) => {
            event.preventDefault();
            if (current === '') {
                words.focus();
                return;
            }
            navigator.clipboard.writeText(current).then(
                () => {
                    toast(t('toastCopiedText'), 'ok');
                },
                () => {
                    toast(t('copyManual'), 'info');
                },
            );
        });
    }
    const use = root.querySelector('button[data-banner-use]');
    if (use instanceof HTMLButtonElement) {
        use.hidden = false;
        use.addEventListener('click', (event) => {
            event.preventDefault();
            if (current === '') {
                words.focus();
                return;
            }
            try {
                session()?.setItem(BANNER_KEY, current);
            } catch {
                return;
            }
            navigate('/new');
        });
    }
    render();
}

function bindInsert(doc: Document, button: HTMLButtonElement): void {
    button.hidden = false;
    button.addEventListener('click', (event) => {
        event.preventDefault();
        const tool = button.closest('[data-banner-tool]');
        const own = tool?.querySelector('input[data-banner-words]');
        const source = button.dataset['bannerSource'] === undefined && own instanceof HTMLInputElement ? own : byId(doc, button.dataset['bannerSource'], HTMLInputElement);
        const target = byId(doc, button.dataset['bannerTarget'], HTMLTextAreaElement);
        if (source === null || target === null || target.readOnly || target.disabled) {
            return;
        }
        const result = renderBanner(source.value, chosenFont(tool ?? null));
        if (result.kind !== 'ok') {
            const problem = problemText(result);
            if (problem !== '') {
                toast(problem, 'error');
            }
            source.focus();
            return;
        }
        insertAtTop(target, result.text);
        target.focus();
    });
}

const bound = new WeakSet<HTMLElement>();

export function bindBannerTools(doc: Document, navigate: (path: string) => void): void {
    for (const root of queryAll(doc, '[data-banner-tool]', HTMLElement)) {
        if (!bound.has(root)) {
            bound.add(root);
            bindTool(root, navigate);
        }
    }
    for (const button of queryAll(doc, 'button[data-banner-insert]', HTMLButtonElement)) {
        if (!bound.has(button)) {
            bound.add(button);
            bindInsert(doc, button);
        }
    }
}
