import { DM_WORKER, E2E_WORKER } from 'virtual:doxland-client-assets';

import { query, queryAll } from '../lib/dom';
import { endPageTasks } from '../lib/page-tasks';
import { pinned } from '../nav/pages';
import { definePage } from '../nav/registry';

function bindFriendInvites(root: HTMLElement, signal: AbortSignal): void {
    const form = query(root, 'form[data-crew-invite]', HTMLFormElement);
    const field = form === null ? null : query(form, 'input[name=username]', HTMLInputElement);
    for (const button of queryAll(root, 'button[data-crew-invite-friend]', HTMLButtonElement)) {
        if (form === null || field === null) {
            button.hidden = true;
            continue;
        }
        button.addEventListener(
            'click',
            () => {
                field.value = button.dataset['crewInviteFriend'] ?? '';
                button.disabled = true;
                form.requestSubmit();
            },
            { signal },
        );
    }
}

definePage('crew', (ctx) => {
    bindFriendInvites(ctx.root, ctx.signal);
    const dm = DM_WORKER;
    if (dm !== null) {
        void pinned('crew-client', () => import('../lib/crew-client')).then(
            ({ startCrew }) => {
                if (!ctx.signal.aborted) {
                    startCrew(document, E2E_WORKER, dm);
                }
            },
            () => undefined,
        );
    }
    return {
        destroy: () => {
            endPageTasks();
        },
    };
});
