import { bindOrderPage, browserOrderEnvironment } from '../lib/order';
import { definePage } from '../nav/registry';

definePage('order', (ctx) => {
    const page = bindOrderPage(ctx.root, {
        ...browserOrderEnvironment(),
        navigate: (path) => {
            ctx.navigate(path, { replace: true });
        },
    });
    return {
        destroy: () => {
            page?.stop();
        },
    };
});
