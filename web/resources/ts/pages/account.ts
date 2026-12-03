import { E2E_WORKER } from 'virtual:doxland-client-assets';

import { bindAccountForms } from '../lib/account';
import { bindAccountKeys } from '../lib/account-keys';
import { pinnedWorkerFactory } from '../lib/e2e-client';
import { endPageTasks } from '../lib/page-tasks';
import { bindVaultPage } from '../lib/keyring';
import { bindPasskeys } from '../lib/passkey';
import { bindTelegramPending, bindTelegramWidget, bindWidgetLinks, browserTelegramEnvironment } from '../lib/telegram';
import { definePage } from '../nav/registry';

definePage('account', (ctx) => {
    const e2e = pinnedWorkerFactory(E2E_WORKER, 'doxland-e2e');
    bindAccountForms(ctx.root, ctx.me?.username ?? '');
    bindAccountKeys(ctx.root, e2e);
    bindPasskeys(ctx.root);
    bindWidgetLinks(ctx.root);
    const pending = bindTelegramPending(ctx.root, {
        ...browserTelegramEnvironment(),
        navigate: (path) => {
            ctx.navigate(path, { replace: true });
        },
    });
    bindTelegramWidget(ctx.root);
    void bindVaultPage(document, e2e);
    return {
        destroy: () => {
            pending?.stop();
            endPageTasks();
        },
    };
});
