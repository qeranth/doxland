import { dmEnvironment } from './dm-setup';
import { pinnedWorkerFactory, type PinnedScript } from './e2e-client';
import { USERNAME } from './islands';
import { openSafety } from './messages-page';

export async function showFriendSafety(doc: Document, dmScript: PinnedScript, username: string, opener: HTMLElement): Promise<void> {
    const env = dmEnvironment(pinnedWorkerFactory(dmScript, 'doxland-dm'));
    if (env === null || !USERNAME.test(username)) {
        return;
    }
    await openSafety(doc, env, username, opener);
}
