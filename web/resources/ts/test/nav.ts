const ASSETS = 'a'.repeat(64);

export function envelopeObject(overrides: Record<string, unknown> = {}): Record<string, unknown> {
    return {
        v: 1,
        status: 200,
        url: '/browse',
        title: 'browse - doxland',
        lang: 'en',
        dir: 'ltr',
        head: { robots: null, canonical: null, og: null },
        shell: { head: 'compact', section: 'browse', account: null, session: 'guest', role: 'guest', rank: null, unread: 0, crew: null, theme: 'classic', assets: ASSETS },
        page: { modules: [], class: 'public', tabs: 'browse', focus: null },
        main: '<div class="page"><h1>browse</h1></div>',
        ...overrides,
    };
}

