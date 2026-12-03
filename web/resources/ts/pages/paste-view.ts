import { bindBlockCopy, copySourceText } from '../lib/block-copy';
import { endPageTasks } from '../lib/page-tasks';
import { queryAll } from '../lib/dom';
import { onFirstUse } from '../lib/first-use';
import { currentFragment } from '../lib/fragment';
import { bindLineSelection, bindRangeScroll } from '../lib/lines';
import type { EncryptedPaste } from '../lib/paste-encrypted';
import { bindAbout, bindNext, bindShare } from '../lib/paste-page';
import type { PhotoPageHandle } from '../lib/photo-view';
import { bindReplies } from '../lib/replies';
import { pinned } from '../nav/pages';
import { definePage, type PageContext } from '../nav/registry';

function publicPhotos(ctx: PageContext, keep: (handle: PhotoPageHandle | null) => void): void {
    if (document.getElementById('doxland-photos') === null) {
        return;
    }
    void pinned('paste-pinned', () => import('../lib/paste-pinned')).then((module) => {
        if (!ctx.signal.aborted) {
            keep(
                module.bindPublicPhotoPage(document, (url) => {
                    ctx.navigate(url);
                }),
            );
        }
    });
}

definePage('paste-view', (ctx) => {
    const encrypted = document.getElementById('doxland-e2e-envelope') !== null;
    const root = ctx.root;
    const signal = ctx.signal;
    let sealed: EncryptedPaste | null = null;
    let photos: PhotoPageHandle | null = null;
    if (encrypted) {
        void pinned('paste-encrypted', () => import('../lib/paste-encrypted')).then((module) => {
            if (signal.aborted) {
                return;
            }
            sealed = module.openEncryptedPaste({
                signal,
                photos: async (load) => {
                    const module = await pinned('photo-view', () => import('../lib/photo-view'));
                    photos = signal.aborted ? null : load(module);
                    return photos;
                },
                crew: () => pinned('crew-client', () => import('../lib/crew-client')),
                navigate: (url) => {
                    ctx.navigate(url);
                },
            });
        });
    } else {
        bindBlockCopy(root, () => copySourceText(document));
        for (const table of queryAll(root, '.doc-code table.paste-code', HTMLTableElement)) {
            bindLineSelection(table, { keepKey: false, signal });
        }
        for (const doc of queryAll(root, 'div.doc:not(.doc-code)', HTMLElement)) {
            bindRangeScroll(doc, signal);
        }
        publicPhotos(ctx, (handle) => {
            photos = handle;
        });
    }
    if (root.querySelector('[data-diff-target]') !== null) {
        void pinned('paste-pinned', () => import('../lib/paste-pinned')).then((module) => {
            if (!signal.aborted) {
                void module.bindPinnedDiff(root);
            }
        });
    }
    if (root.querySelector('[data-qr-client]') !== null) {
        void pinned('qr-share', () => import('../lib/qr-share')).then((module) => {
            if (!signal.aborted) {
                module.bindQrClient(root);
            }
        });
    }
    if (root.querySelector('[data-e2e-attach], [data-photo-attach]') !== null) {
        void pinned('paste-pinned', () => import('../lib/paste-pinned')).then((module) => {
            if (!signal.aborted) {
                module.bindPinnedAttachment(root);
            }
        });
    }
    for (const bar of queryAll(root, '[data-reactions][data-react-url]', HTMLElement)) {
        onFirstUse(bar, () => pinned('reactions', () => import('../lib/reactions')).then((module) => module.bindReactions(document)), signal);
    }
    for (const area of queryAll(root, 'textarea[data-mentions]', HTMLTextAreaElement)) {
        area.addEventListener(
            'focus',
            () => {
                void pinned('mentions', () => import('../lib/mentions')).then((module) => {
                    if (!signal.aborted) {
                        module.bindMentions(document);
                    }
                });
            },
            { once: true, signal },
        );
    }
    bindShare(document, { fragment: () => (encrypted ? currentFragment(true) : '') });
    bindNext(document);
    bindAbout(document);
    bindReplies(document);
    return {
        destroy: () => {
            sealed?.destroy();
            sealed = null;
            photos?.releaseAll();
            photos = null;
            endPageTasks();
        },
    };
});
