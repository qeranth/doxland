import { spawn } from 'node:child_process';
import { mkdirSync, readFileSync, writeFileSync, rmSync } from 'node:fs';
import { homedir } from 'node:os';
import { join } from 'node:path';
import { deflateSync } from 'node:zlib';

const BASE = process.env.DOXLAND_SEED_SITE ?? 'http://127.0.0.1:21080';
const CHROMIUM = process.env.DOXLAND_SEED_CHROMIUM ?? '/snap/bin/chromium';
const ROOT = join(homedir(), 'snap', 'chromium', 'common', 'doxland-seed');
const STEP_MS = 45_000;
const POLL_MS = 150;
const USERS = ['ayla_dev', 'zoe_writes', 'mert_codes', 'deniz_ops'];
const STAFF = ['qa_admin', 'qa_moderator'];
const CREWS = [
    { owner: 'ayla_dev', name: 'Needle Circle', tag: 'ndl', members: ['zoe_writes'] },
    { owner: 'mert_codes', name: 'Signal Garden', tag: 'sgd', members: ['deniz_ops'] },
];
const GROUP = { owner: 'ayla_dev', name: 'weekend climbers', topic: 'routes, rides and rain checks', members: ['zoe_writes', 'mert_codes'] };

class SeedError extends Error {}
class Skip extends Error {}

const report = { done: [], skipped: [] };

function credentials() {
    const file = process.env.DOXLAND_SEED_CREDENTIALS_FILE;
    if (!file) throw new SeedError('DOXLAND_SEED_CREDENTIALS_FILE is not set');
    const values = new Map();
    for (const line of readFileSync(file, 'utf8').split('\n')) {
        const at = line.indexOf('=');
        if (at > 0) values.set(line.slice(0, at), line.slice(at + 1));
    }
    const out = new Map();
    for (const key of [...Array.from({ length: 8 }, (_, n) => `USER_${n + 1}`), 'ADMIN', 'MODERATOR']) {
        const name = values.get(`DOXLAND_QA_${key}_USERNAME`);
        const password = values.get(`DOXLAND_QA_${key}_PASSWORD`);
        if (name && password) out.set(name, password);
    }
    for (const user of USERS) if (!out.has(user)) throw new SeedError(`no seeded password for ${user} (stack.sh seed creates it)`);
    return out;
}

function crc32(bytes) {
    let c = ~0;
    for (const b of bytes) {
        c ^= b;
        for (let k = 0; k < 8; k++) c = (c >>> 1) ^ (0xedb88320 & -(c & 1));
    }
    return ~c >>> 0;
}

function chunk(type, data) {
    const out = Buffer.alloc(12 + data.length);
    out.writeUInt32BE(data.length, 0);
    out.write(type, 4, 'ascii');
    data.copy(out, 8);
    out.writeUInt32BE(crc32(out.subarray(4, 8 + data.length)), 8 + data.length);
    return out;
}

function syntheticPng(seed, size = 96) {
    const rows = [];
    for (let y = 0; y < size; y++) {
        const row = Buffer.alloc(1 + size * 3);
        for (let x = 0; x < size; x++) {
            const band = Math.floor((x + y + seed * 17) / 12) % 4;
            row[1 + x * 3] = (40 + band * 50 + seed * 30) & 255;
            row[2 + x * 3] = (90 + ((x * 3 + seed * 11) % 120)) & 255;
            row[3 + x * 3] = (160 - band * 30 + y) & 255;
        }
        rows.push(row);
    }
    const header = Buffer.alloc(13);
    header.writeUInt32BE(size, 0);
    header.writeUInt32BE(size, 4);
    header.set([8, 2, 0, 0, 0], 8);
    return Buffer.concat([Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]), chunk('IHDR', header),
        chunk('IDAT', deflateSync(Buffer.concat(rows))), chunk('IEND', Buffer.alloc(0))]);
}

class Browser {
    constructor(name) {
        this.dir = join(ROOT, name);
        this.id = 0;
        this.pending = new Map();
        this.events = [];
        this.handlers = new Map();
    }

    async start() {
        mkdirSync(this.dir, { recursive: true, mode: 0o700 });
        this.proc = spawn(CHROMIUM, ['--headless=new', '--remote-debugging-port=0', `--user-data-dir=${this.dir}`, '--lang=en-US',
            '--no-first-run', '--no-default-browser-check', '--disable-gpu', '--disable-extensions', '--window-size=1280,900',
            'about:blank'], { stdio: ['ignore', 'ignore', 'pipe'] });
        const url = await new Promise((resolve, reject) => {
            let seen = '';
            const timer = setTimeout(() => reject(new SeedError('chromium did not start')), STEP_MS);
            this.proc.stderr.on('data', (d) => {
                seen = (seen + d.toString()).slice(-4096);
                const m = seen.match(/DevTools listening on (ws:\/\/\S+)/);
                if (m) {
                    clearTimeout(timer);
                    resolve(m[1]);
                }
            });
            this.proc.on('exit', () => reject(new SeedError('chromium exited during start')));
        });
        this.ws = new WebSocket(url);
        await new Promise((resolve, reject) => {
            this.ws.onopen = resolve;
            this.ws.onerror = () => reject(new SeedError('cannot reach chromium'));
        });
        this.ws.onmessage = (msg) => {
            const data = JSON.parse(msg.data);
            if (data.id && this.pending.has(data.id)) {
                const { resolve, reject } = this.pending.get(data.id);
                this.pending.delete(data.id);
                if (data.error) reject(new SeedError(data.error.message));
                else resolve(data.result);
            } else if (data.method) {
                this.events.push(data);
                if (this.events.length > 200) this.events.shift();
                this.handlers.get(data.method)?.(data.params);
            }
        };
        const { targetId } = await this.send('Target.createTarget', { url: 'about:blank' });
        const { sessionId } = await this.send('Target.attachToTarget', { targetId, flatten: true });
        this.session = sessionId;
        await this.send('Page.enable', {}, sessionId);
        await this.send('Runtime.enable', {}, sessionId);
        await this.send('Page.bringToFront', {}, sessionId);
        await this.send('Emulation.setFocusEmulationEnabled', { enabled: true }, sessionId);
    }

    send(method, params = {}, sessionId) {
        const id = ++this.id;
        const body = { id, method, params };
        if (sessionId) body.sessionId = sessionId;
        return new Promise((resolve, reject) => {
            this.pending.set(id, { resolve, reject });
            this.ws.send(JSON.stringify(body));
            setTimeout(() => {
                if (this.pending.delete(id)) reject(new SeedError(`${method} timed out`));
            }, STEP_MS);
        });
    }

    page(method, params) {
        return this.send(method, params, this.session);
    }

    async eval(expression) {
        const { result, exceptionDetails } = await this.page('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
        if (exceptionDetails) throw new SeedError(`page script failed: ${(exceptionDetails.exception?.description ?? exceptionDetails.text).split('\n')[0]}`);
        return result.value;
    }

    async waitFor(what, expression, ms = STEP_MS) {
        const until = Date.now() + ms;
        while (Date.now() < until) {
            const value = await this.eval(expression).catch(() => undefined);
            if (value) return value;
            await new Promise((r) => setTimeout(r, POLL_MS));
        }
        throw new SeedError(`waited too long for ${what}`);
    }

    async open(path) {
        const mark = JSON.stringify(`seed-${Date.now()}-${Math.random()}`);
        await this.eval(`window.seedPage = ${mark}, true`).catch(() => undefined);
        await this.page('Page.navigate', { url: BASE + path });
        await this.waitFor(`${path} to load`, `window.seedPage !== ${mark} && document.readyState === 'complete' && location.pathname !== 'blank'`);
        return this.eval('location.pathname');
    }

    async exists(selector) {
        return this.eval(`!!document.querySelector(${JSON.stringify(selector)})`);
    }

    async setFiles(selector, files) {
        const { root } = await this.page('DOM.getDocument', { depth: 0 });
        const { nodeId } = await this.page('DOM.querySelector', { nodeId: root.nodeId, selector });
        if (!nodeId) throw new SeedError(`no file input ${selector}`);
        await this.page('DOM.setFileInputFiles', { nodeId, files });
    }

    async type(selector, text) {
        const where = await this.eval(`(() => { const el = document.querySelector(${JSON.stringify(selector)}); if (!el) return location.pathname; el.focus(); el.value = ${JSON.stringify(text)};
            el.dispatchEvent(new Event('input', { bubbles: true })); return ''; })()`);
        if (where) throw new SeedError(`no ${selector} on ${where}`);
    }

    async stop() {
        try {
            if (this.ws?.readyState === WebSocket.OPEN) {
                await Promise.race([this.send('Browser.close'), new Promise((resolve) => setTimeout(resolve, 5_000))]).catch(() => undefined);
            }
            this.ws?.close();
        } finally {
            this.proc?.kill('SIGTERM');
        }
    }
}

async function signIn(b, user, password) {
    await b.page('Network.clearBrowserCookies');
    await b.open('/login');
    if (!(await b.exists('form[data-account-keys="login"]'))) throw new SeedError(`no sign-in form for ${user}`);
    let outcome = '';
    for (let attempt = 0; attempt < 2 && outcome !== 'in'; attempt++) {
        if (await b.exists('#username')) await b.type('#username', user);
        await b.type('form[data-account-keys="login"] input[type="password"]', password);
        await b.eval(`document.documentElement.dataset.seedOld = '1', document.querySelector('form[data-account-keys="login"]').requestSubmit(), true`);
        outcome = await b.waitFor(`${user} to sign in`, `!document.documentElement.dataset.seedOld && document.readyState === 'complete' && (location.pathname !== '/login' ? 'in'
            : (document.querySelector('#login-error, [role="alert"], .error-summary')?.textContent.trim().slice(0, 160) || false))`);
        if (outcome !== 'in' && !(await b.exists('form[data-account-keys="login"] input[name="legacy_upgrade"]'))) break;
    }
    if (outcome !== 'in') throw new SeedError(`${user} could not sign in: ${outcome}`);
}

const composerReady = `(() => { const f = document.querySelector('[data-dm-compose]'); if (!f) return false;
    const busy = [...f.querySelectorAll('[data-dm-line]')].some((p) => !p.hidden && ['locked', 'setting_up'].includes(p.dataset.dmLine));
    return !busy && f.querySelector('button[data-dm-send]:not([disabled])') !== null; })()`;

async function sendInComposer(b, text, photo) {
    await b.waitFor('the composer', composerReady);
    if (photo && (await b.exists('input[data-dm-photos-input]')) && !(await b.eval(`document.querySelector('[data-dm-photos]')?.disabled ?? true`))) {
        await b.setFiles('input[data-dm-photos-input]', [photo]);
        await b.waitFor('the photo upload', `[...document.querySelectorAll('[data-dm-tiles] li')].length > 0 &&
            ![...document.querySelectorAll('[data-dm-tiles] li')].some((li) => li.getAttribute('aria-busy') === 'true')`);
    }
    const sent = `[...document.querySelectorAll('[data-dm-thread] li, [data-group-thread] li')].some((li) => li.textContent.includes(${JSON.stringify(text)})
        && (li.querySelector('.dm-state')?.dataset.state ?? 'sent') === 'sent') && document.querySelector('textarea[data-dm-text]').value === ''`;
    for (let attempt = 1; ; attempt++) {
        await b.waitFor('the composer', composerReady);
        await b.type('textarea[data-dm-text]', text);
        await b.eval(`document.querySelector('[data-dm-compose]').requestSubmit(), true`);
        try {
            await b.waitFor(`"${text}" to be sent`, sent);
            return;
        } catch (e) {
            const state = await b.eval(`[document.querySelector('[data-dm-status]')?.textContent.trim(),
                ...[...document.querySelectorAll('[data-dm-line]')].filter((p) => !p.hidden).map((p) => p.dataset.dmLine)].filter(Boolean).join(', ')`);
            if (attempt >= 3) throw new SeedError(`${e.message} (composer: ${state || 'no status'})`);
            await new Promise((r) => setTimeout(r, 20_000));
            await b.open(await b.eval('location.pathname'));
        }
    }
}

async function expectReadable(b, path, text) {
    await b.open(path);
    await b.waitFor(`"${text}" to be readable at ${path}`, `[...document.querySelectorAll('[data-dm-thread] li, [data-group-thread] li')]
        .some((li) => li.textContent.includes(${JSON.stringify(text)}))`);
}

async function step(name, fn) {
    try {
        await fn();
        report.done.push(name);
    } catch (e) {
        if (e instanceof Skip) report.skipped.push(`${name}: ${e.message}`);
        else throw new SeedError(`${name}: ${e.message}`);
    }
}

async function seedMessages(browsers, photo) {
    const pairs = [['ayla_dev', 'zoe_writes', 'the night bus leaves at 23:40, see you there'],
        ['zoe_writes', 'mert_codes', 'the diff you sent compiles now'], ['mert_codes', 'ayla_dev', 'photos from saturday']];
    for (const [from, to, text] of pairs) {
        await step(`message ${from} to ${to}`, async () => {
            const b = browsers.get(from);
            await b.open(`/messages/${to}`);
            const state = await b.eval(`document.querySelector('[data-messages]')?.dataset.state ?? 'missing'`);
            if (state !== 'ready') throw new Skip(`the conversation is ${state}`);
            const known = await b.eval(`[...document.querySelectorAll('[data-dm-thread] li')].some((li) => li.textContent.includes(${JSON.stringify(text)}))`);
            if (!known) await sendInComposer(b, text, from === 'mert_codes' ? photo : null);
            await expectReadable(browsers.get(to), `/messages/${from}`, text);
        });
    }
}

async function armedCrewForm(owner, tag) {
    const radio = 'input[name="visibility"][value="crew"]';
    for (let attempt = 0; attempt < 6; attempt++) {
        await owner.open(`/crew/${tag}`);
        await new Promise((r) => setTimeout(r, 3_000));
        await owner.open('/new');
        if (!(await owner.exists(radio))) throw new Skip('no crew visibility on the new paste form');
        const armed = `(() => { const r = document.querySelector('${radio}'); return !!r && !r.disabled && r.dataset.crewArmed === '1'; })()`;
        if (await owner.waitFor('the crew key on this device', armed, 20_000).catch(() => false)) return;
    }
    throw new SeedError(`the crew key of ${tag} never became ready on the owner's device`);
}

async function seedCrew(browsers, crew) {
    await step(`crew ${crew.tag}`, async () => {
        const owner = browsers.get(crew.owner);
        await owner.open('/');
        const status = await owner.eval(`fetch('/crew/${crew.tag}', { credentials: 'same-origin' }).then((r) => r.status)`);
        if (status !== 200) {
            await owner.open('/crews/new');
            if (!(await owner.exists('form input[name="tag"]'))) throw new Skip('the owner is already in another crew');
            await owner.type('#crew-name', crew.name);
            await owner.type('#crew-tag', crew.tag);
            await owner.type('#crew-description', 'a QA crew created by the seed');
            await owner.eval(`document.querySelector('input[name="join_policy"][value="invite"]').checked = true;
                document.querySelector('#crew-tag').form.requestSubmit(), true`);
            await owner.waitFor('the crew page', `location.pathname === '/crew/${crew.tag}'`);
        }
        await armedCrewForm(owner, crew.tag);
        for (const member of crew.members) {
            await owner.open(`/crew/${crew.tag}/members`);
            const listed = (rows) => `[...document.querySelectorAll(${JSON.stringify(rows)})].some((li) => li.textContent.includes(${JSON.stringify(member)}))`;
            if (await owner.eval(listed('ol.crew-members li'))) continue;
            const pending = `!!document.querySelector('form[action$="/invites/${member}/cancel"]')`;
            if (!(await owner.eval(pending))) {
                const invited = await owner.eval(`(() => { const f = document.querySelector('form[data-crew-invite]'); const u = f?.querySelector('input[name="username"]');
                    if (!u) return false; u.value = ${JSON.stringify(member)}; f.requestSubmit(); return true; })()`);
                if (!invited) throw new Skip('no invitation form on the members page');
                await owner.waitFor(`the invitation of ${member}`, `document.readyState === 'complete' && ${pending}`);
            }
            const guest = browsers.get(member);
            await guest.open(`/crew/${crew.tag}`);
            const joined = await guest.eval(`(() => { const f = document.querySelector('form[action$="/crew/${crew.tag}/join"]');
                if (!f) return false; f.requestSubmit(); return true; })()`);
            if (!joined) throw new SeedError(`${member} has no invitation to ${crew.tag}`);
            await guest.waitFor('the crew join', `document.readyState === 'complete' && !document.querySelector('form[action$="/crew/${crew.tag}/join"]')`);
        }
    });
    await step(`members-only paste of ${crew.tag}`, async () => {
        const owner = browsers.get(crew.owner);
        const radio = 'input[name="visibility"][value="crew"]';
        const landed = `/^\\/p\\/[0-9A-Za-z]{12}(?:\\/token)?$/.test(location.pathname)`;
        for (let attempt = 1; ; attempt++) {
            await armedCrewForm(owner, crew.tag);
            await owner.eval(`document.querySelector('${radio}').click(), true`);
            await owner.waitFor('the crew choice', `document.querySelector('${radio}').checked`);
            await owner.type('#title', `${crew.name}: meeting notes`);
            await owner.type('#content', `agenda for ${crew.name}\n- routes\n- gear swap\n- next meet`);
            await owner.eval(`document.querySelector('${radio}').form.requestSubmit(), true`);
            if (await owner.waitFor('the members-only paste', landed, 20_000).catch(() => false)) break;
            if (attempt >= 5) throw new SeedError(`the members-only paste of ${crew.tag} was not created`);
            await new Promise((r) => setTimeout(r, 61_000));
        }
    });
    await step(`crew chat of ${crew.tag}`, async () => {
        const owner = browsers.get(crew.owner);
        await owner.open(`/crew/${crew.tag}/chat`);
        if (!(await owner.exists('[data-group][data-family="crew"]'))) throw new Skip('the crew chat page is not built');
        const text = `welcome to ${crew.name}`;
        await sendInComposer(owner, text, null);
        for (const member of crew.members) await expectReadable(browsers.get(member), `/crew/${crew.tag}/chat`, text);
    });
}

async function seedGroup(browsers, photo) {
    await step(`group "${GROUP.name}"`, async () => {
        const owner = browsers.get(GROUP.owner);
        await owner.open('/groups');
        if (!(await owner.exists('[data-groups]'))) throw new Skip('the groups page is not built');
        let path = await owner.waitFor('the decrypted group list', `(() => { const rows = [...document.querySelectorAll('[data-groups] [data-group-row] a[href]')];
            const hit = rows.find((a) => a.textContent.includes(${JSON.stringify(GROUP.name)}));
            if (hit) return new URL(hit.href).pathname;
            return document.querySelector('[data-groups][data-state="ready"], [data-groups] .empty, [data-groups] p.meta') ? 'none' : false; })()`, 15_000).catch(() => 'none');
        if (path === 'none') {
            await owner.open('/groups/new');
            await owner.waitFor('the group form', `!!document.querySelector('[data-group-create] button[type="submit"]:not([disabled])')`);
            await owner.type('input[data-group-field="name"]', GROUP.name);
            await owner.type('textarea[data-group-field="topic"]', GROUP.topic);
            for (const member of GROUP.members) {
                await owner.eval(`(() => { const box = document.querySelector('input[data-group-friend][value=${JSON.stringify(member)}]');
                    if (box && !box.checked) box.click(); return true; })()`);
            }
            await owner.eval(`document.querySelector('[data-group-create]').requestSubmit(), true`);
            path = await owner.waitFor('the new group', `/^\\/groups\\/[A-Za-z0-9_-]{22}$/.test(location.pathname) && location.pathname`);
        }
        const text = 'anyone up for saturday?';
        await owner.open(path);
        const sent = await owner.eval(`[...document.querySelectorAll('[data-group-thread] li, [data-dm-thread] li')].some((li) => li.textContent.includes(${JSON.stringify(text)}))`);
        if (!sent) await sendInComposer(owner, text, photo);
        for (const member of GROUP.members) await expectReadable(browsers.get(member), path, text);
    });
}

function withholdRotation(value) {
    if (Array.isArray(value)) return value.reduce((n, v) => n + withholdRotation(v), 0);
    if (value === null || typeof value !== 'object') return 0;
    let n = 0;
    for (const [k, v] of Object.entries(value)) {
        if (k === 'rotation_due' && v === true) {
            value[k] = false;
            n++;
        } else n += withholdRotation(v);
    }
    return n;
}

async function withholdingDouble(b) {
    let withheld = 0;
    b.handlers.set('Fetch.requestPaused', async ({ requestId, responseStatusCode, responseHeaders }) => {
        const { body, base64Encoded } = await b.page('Fetch.getResponseBody', { requestId });
        const text = base64Encoded ? Buffer.from(body, 'base64').toString('utf8') : body;
        let out = text;
        try {
            const data = JSON.parse(text);
            withheld += withholdRotation(data);
            out = JSON.stringify(data);
        } catch {
            out = text;
        }
        const headers = (responseHeaders ?? []).filter((h) => h.name.toLowerCase() !== 'content-length');
        await b.page('Fetch.fulfillRequest', { requestId, responseCode: responseStatusCode, responseHeaders: headers,
            body: Buffer.from(out).toString('base64') });
    });
    await b.page('Fetch.enable', { patterns: [{ urlPattern: '*/j/dm/groups*', requestStage: 'Response' }] });
    return () => withheld;
}

async function groupPath(b) {
    await b.open('/groups');
    return b.waitFor(`the group "${GROUP.name}"`, `(() => { const hit = [...document.querySelectorAll('[data-groups] [data-group-row] a[href]')]
        .find((a) => a.textContent.includes(${JSON.stringify(GROUP.name)})); return hit ? new URL(hit.href).pathname : false; })()`);
}

async function drillGroupRemoval(browsers) {
    const owner = browsers.get(GROUP.owner);
    const sender = browsers.get('zoe_writes');
    const removed = browsers.get('mert_codes');
    const path = await groupPath(owner);
    await owner.open(`${path}/members`);
    const before = Number(await owner.eval(`document.querySelector('[data-group]')?.dataset.epoch ?? 0`));
    if (!(await owner.exists('button[data-group-remove="mert_codes"]'))) throw new SeedError('mert_codes is not a member to remove (stack.sh seed first)');
    const withheld = await withholdingDouble(sender);
    owner.handlers.set('Page.javascriptDialogOpening', () => owner.page('Page.handleJavaScriptDialog', { accept: true }));
    await owner.eval(`document.querySelector('button[data-group-remove="mert_codes"]').click(), true`);
    await owner.waitFor('the removal', `!document.querySelector('[data-member="mert_codes"]')`);
    const text = `after the removal ${Date.now().toString(36)}`;
    await sender.open(path);
    await sendInComposer(sender, text, null);
    await sender.open(path);
    const after = Number(await sender.eval(`document.querySelector('[data-group]')?.dataset.epoch ?? 0`));
    if (!(after > before)) throw new SeedError(`the sender's device did not start a new epoch on its own (epoch ${before} -> ${after})`);
    await removed.open('/');
    const status = await removed.eval(`fetch(${JSON.stringify(path)}, { credentials: 'same-origin' }).then((r) => r.status)`);
    if (status !== 404) throw new SeedError(`the removed member still opens the group (${status})`);
    process.stdout.write(`drill: removal re-keyed from epoch ${before} to ${after} with ${withheld()} rotation flags withheld; the removed member gets 404\n`);
}

async function main() {
    const drill = process.argv[2] === 'drill-group-removal';
    const passwords = credentials();
    mkdirSync(ROOT, { recursive: true, mode: 0o700 });
    const photo = join(ROOT, 'seed-photo.png');
    writeFileSync(photo, syntheticPng(3), { mode: 0o600 });
    const browsers = new Map();
    try {
        for (const user of drill ? [GROUP.owner, 'zoe_writes', 'mert_codes'] : USERS) {
            const b = new Browser(user);
            browsers.set(user, b);
            await b.start();
            await signIn(b, user, passwords.get(user));
            await b.open('/messages');
            await b.waitFor(`the message device of ${user}`, `!document.querySelector('[data-dm-line="setting_up"]:not([hidden])')`);
        }
        if (drill) {
            await drillGroupRemoval(browsers);
            return;
        }
        await seedMessages(browsers, photo);
        for (const crew of CREWS) await seedCrew(browsers, crew);
        await seedGroup(browsers, photo);
        await step('staff sign-in keys', async () => {
            for (const user of STAFF) {
                if (!passwords.has(user)) throw new Skip(`no seeded password for ${user}`);
                const b = new Browser(user);
                browsers.set(user, b);
                await b.start();
                await signIn(b, user, passwords.get(user));
            }
        });
    } finally {
        await Promise.all([...browsers.values()].map((b) => b.stop()));
        rmSync(photo, { force: true });
    }
    process.stdout.write(`seed (social): ${report.done.length} steps done${report.skipped.length ? `, skipped: ${report.skipped.join('; ')}` : ''}\n`);
}

main().catch((e) => {
    process.stderr.write(`seed (social): ${e instanceof SeedError ? e.message : 'unexpected failure'}\n`);
    process.exit(1);
});
