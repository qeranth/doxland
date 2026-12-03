import { query } from './dom';
import { show } from './e2e-ui';
import { linkFragment, parseFragment, rememberLink, secretItem } from './fragment';
import { t } from './i18n';
import { encodeQr, qrAscii, qrSvg, qrUnicode } from './qr';

const PASTE_ID = /^[0-9A-Za-z]{12}$/;

export function shareUrl(origin: string, pasteId: string, fragment: string): string | null {
    const secret = secretItem(parseFragment(fragment));
    return secret === null ? null : `${origin}/p/${pasteId}#${secret}`;
}

export function bindQrClient(root: ParentNode): boolean {
    const client = query(root, '[data-qr-client]', HTMLElement);
    const pasteId = client?.dataset['pasteId'] ?? '';
    if (client === null || !PASTE_ID.test(pasteId)) {
        return false;
    }
    const status = query(client, '[data-qr-status]', HTMLElement);
    const codes = query(client, '[data-qr-codes]', HTMLElement);
    const unicode = query(client, 'pre[data-qr-unicode]', HTMLElement);
    const ascii = query(client, 'pre[data-qr-ascii]', HTMLElement);
    const download = query(client, 'button[data-qr-download]', HTMLButtonElement);
    rememberLink(location.hash);
    const url = shareUrl(location.origin, pasteId, linkFragment());
    if (url === null) {
        show(status, 'info', t('qrNeedsKey'));
        return true;
    }
    let code;
    try {
        code = encodeQr(url);
    } catch {
        show(status, 'error', t('qrFailed'));
        return true;
    }
    if (unicode !== null) {
        unicode.textContent = qrUnicode(code);
        unicode.hidden = false;
    }
    if (ascii !== null) {
        ascii.textContent = qrAscii(code);
        ascii.hidden = false;
    }
    if (codes !== null) {
        codes.hidden = false;
    }
    for (const node of root.querySelectorAll('[data-qr-url]')) {
        node.textContent = url;
    }
    for (const node of root.querySelectorAll<HTMLElement>('[data-qr-url-hint]')) {
        node.hidden = true;
    }
    show(status, 'ok', t('qrReady'));
    if (download !== null) {
        download.textContent = t('qrDownload');
        download.hidden = false;
        download.addEventListener('click', (event) => {
            event.preventDefault();
            const href = URL.createObjectURL(new Blob([qrSvg(code)], { type: 'image/svg+xml' }));
            const link = document.createElement('a');
            link.href = href;
            link.download = `${pasteId}-qr.svg`;
            link.rel = 'noopener';
            link.hidden = true;
            document.body.append(link);
            try {
                link.click();
            } finally {
                link.remove();
                setTimeout(() => {
                    URL.revokeObjectURL(href);
                }, 0);
            }
        });
    }
    return true;
}
