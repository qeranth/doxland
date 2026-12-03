import { E2E_WORKER } from 'virtual:doxland-client-assets';

import { pinnedWorkerFactory } from '../lib/e2e-client';
import { endPageTasks } from '../lib/page-tasks';
import { bindVaultPage } from '../lib/keyring';
import { definePage } from '../nav/registry';

definePage('inbox', () => {
    void bindVaultPage(document, pinnedWorkerFactory(E2E_WORKER, 'doxland-e2e'));
    return {
        destroy: () => {
            endPageTasks();
        },
    };
});
