import { bindLive } from '../lib/live';
import { definePage } from '../nav/registry';

definePage('live', (ctx) => {
    const poller = bindLive(document, {
        navigate: (path) => {
            ctx.navigate(path, { replace: true });
        },
    });
    return {
        destroy: () => {
            poller?.stop();
        },
    };
});
