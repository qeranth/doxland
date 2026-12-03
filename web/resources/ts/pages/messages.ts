import { DM_WORKER, E2E_WORKER } from 'virtual:doxland-client-assets';

import { endPageTasks } from '../lib/page-tasks';
import { queryAll } from '../lib/dom';
import { t } from '../lib/i18n';
import { pinned } from '../nav/pages';
import { definePage, type PageContext } from '../nav/registry';

function closeCompose(root: HTMLElement): void {
    for (const status of queryAll(root, '[data-dm-status]', HTMLElement)) {
        status.textContent = t('messagesOffline');
    }
    for (const form of queryAll(root, 'form[data-dm-compose]', HTMLFormElement)) {
        for (const control of form.elements) {
            if (control instanceof HTMLTextAreaElement || control instanceof HTMLButtonElement) {
                control.disabled = true;
            }
        }
    }
}

function clearComposers(ctx: PageContext): void {
    for (const area of queryAll(ctx.root, 'form[data-dm-compose] textarea', HTMLTextAreaElement)) {
        area.value = '';
    }
}

definePage('messages', (ctx) => {
    const dm = DM_WORKER;
    if (dm === null) {
        closeCompose(ctx.root);
    } else {
        void pinned('messages-page', () => import('../lib/messages-page')).then(
            ({ startMessages }) => {
                if (!ctx.signal.aborted) {
                    startMessages(document, E2E_WORKER, dm, {
                        signal: ctx.signal,
                        reload: () => {
                            ctx.navigate(location.pathname, { replace: true, keepScroll: true });
                        },
                    });
                }
            },
            () => {
                closeCompose(ctx.root);
            },
        );
    }
    return {
        destroy: () => {
            clearComposers(ctx);
            endPageTasks();
        },
    };
});
