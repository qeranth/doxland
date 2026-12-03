import { DM_WORKER } from 'virtual:doxland-client-assets';

import { endPageTasks } from '../lib/page-tasks';
import { queryAll } from '../lib/dom';
import { pinned } from '../nav/pages';
import { definePage } from '../nav/registry';

definePage('friends', (ctx) => {
    const dm = DM_WORKER;
    for (const button of queryAll(ctx.root, 'button[data-friend-safety][data-user]', HTMLButtonElement)) {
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
    return {
        destroy: () => {
            endPageTasks();
        },
    };
});
