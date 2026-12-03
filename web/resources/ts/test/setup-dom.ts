import { beforeEach } from 'vitest';

import { installCatalog } from './catalog';

beforeEach(() => {
    installCatalog('en');
});
