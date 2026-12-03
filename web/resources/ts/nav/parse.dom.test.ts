import { afterEach, describe, expect, it, vi } from 'vitest';

const ORIGIN = location.origin;

async function fresh(): Promise<typeof import('./parse')> {
    vi.resetModules();
    return await import('./parse');
}

afterEach(() => {
    vi.unstubAllGlobals();
});

describe('the fragment parser', () => {
    it('imports allowed markup, keeps islands that the parser hoisted and counts nothing', async () => {
        const parse = await fresh();
        expect(parse.installNavPolicy()).toBe(true);
        const fragment = parse.parseMain('<script type="application/json" id="doxland-photos">{"a":1}</script><div class="page"><h1 id="t">title</h1><form method="post" action="/new"><input name="_token" value="x"><button>[ go ]</button></form><a href="/browse">b</a></div>', document, ORIGIN);
        expect(fragment).not.toBeNull();
        const holder = document.createElement('div');
        holder.append(fragment ?? '');
        expect(holder.firstElementChild?.id).toBe('doxland-photos');
        expect(holder.querySelector('h1')?.textContent).toBe('title');
        expect(parse.refusals()).toBe(0);
    });

    it('refuses the whole fragment for anything outside the templates\' rules, and counts each refusal', async () => {
        const parse = await fresh();
        parse.installNavPolicy();
        const refused = [
            '<script>alert(1)</script>',
            '<script type="module" src="/build/assets/x.js"></script>',
            '<script type="application/json" id="unknown-island">{}</script>',
            '<script type="application/json" id="doxland-me">{}</script>',
            '<div style="color:red">x</div>',
            '<img src="/x.png" onerror="x()">',
            '<a href="javascript:alert(1)">x</a>',
            '<a href=" JAVA\nSCRIPT:alert(1)">x</a>',
            '<img src="data:image/png;base64,AAAA">',
            '<form action="https://elsewhere.test/steal"><button>x</button></form>',
            '<button formaction="https://elsewhere.test/x">x</button>',
            '<iframe src="/x"></iframe>',
            '<object data="/x"></object>',
            '<embed src="/x">',
            '<base href="/">',
            '<meta http-equiv="refresh" content="0">',
            '<link rel="stylesheet" href="/x.css">',
            '<style>body{}</style>',
            '<svg><script>x</script></svg>',
            '<div nonce="abc">x</div>',
            '<main id="main">x</main>',
            '<div id="main">x</div>',
            '<template><p>x</p></template>',
        ];
        for (const markup of refused) {
            expect(parse.parseMain(markup, document, ORIGIN), markup).toBeNull();
        }
        expect(parse.refusals()).toBe(refused.length);
    });

    it('creates the doxland-nav policy once and lets it pass only the string it was just given', async () => {
        const created: { name: string; rules: { createHTML(input: string): string } }[] = [];
        vi.stubGlobal('trustedTypes', {
            createPolicy: (name: string, rules: { createHTML(input: string): string }) => {
                created.push({ name, rules });
                return { createHTML: (input: string) => rules.createHTML(input) };
            },
        });
        const parse = await fresh();
        expect(parse.installNavPolicy()).toBe(true);
        expect(parse.installNavPolicy()).toBe(true);
        expect(created.map((item) => item.name)).toEqual(['doxland-nav']);
        expect(() => created[0]?.rules.createHTML('<p>not validated</p>')).toThrow();
        expect(parse.parseMain('<p>validated</p>', document, ORIGIN)).not.toBeNull();
        expect(() => created[0]?.rules.createHTML('<p>validated</p>')).toThrow();
        expect(parse.dangerousUrl('  data:text/html,x')).toBe(true);
        expect(parse.dangerousUrl('/p/abc#k2=x')).toBe(false);
    });

    it('stays off when the policy cannot be created', async () => {
        vi.stubGlobal('trustedTypes', {
            createPolicy: () => {
                throw new TypeError('not allowed by the policy');
            },
        });
        const parse = await fresh();
        expect(parse.installNavPolicy()).toBe(false);
        expect(parse.parseMain('<p>x</p>', document, ORIGIN)).toBeNull();
    });
});
