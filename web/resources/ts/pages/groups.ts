import { DM_WORKER, E2E_WORKER } from 'virtual:doxland-client-assets';

import { endPageTasks } from '../lib/page-tasks';
import { queryAll } from '../lib/dom';
import { pinned } from '../nav/pages';
import { definePage } from '../nav/registry';

definePage('groups', (ctx) => {
    const dm = DM_WORKER;
    for (const button of queryAll(ctx.root, 'button[data-member-safety][data-user], button[data-friend-safety][data-user]', HTMLButtonElement)) {
        if (dm === null) {
            button.hidden = true;
            continue;
        }
        button.addEventListener(
            'click',
            (event) => {
                event.preventDefault();
                const name = button.dataset['user'] ?? '';
                void pinned('friends-client', () => import('../lib/friends-client')).then((module) => module.showFriendSafety(document, dm, name, button));
            },
            { signal: ctx.signal },
        );
    }
    if (dm !== null) {
        void pinned('group-page', () => import('../lib/group-page')).then(
            ({ bootGroups }) => {
                if (!ctx.signal.aborted) {
                    bootGroups(document, E2E_WORKER, dm, {
                        signal: ctx.signal,
                        navigate: (path) => {
                            ctx.navigate(path);
                        },
                        reload: () => {
                            ctx.navigate(location.pathname, { replace: true, keepScroll: true });
                        },
                    });
                }
            },
            () => undefined,
        );
    }
    return {
        destroy: () => {
            for (const area of queryAll(ctx.root, 'form[data-dm-compose] textarea', HTMLTextAreaElement)) {
                area.value = '';
            }
            endPageTasks();
        },
    };
});
