import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, statSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, relative, resolve } from 'node:path';

const repo = realpathSync(resolve(import.meta.dirname, '../../../..'));
const web = join(repo, 'web');

function files(root) {
    const out = new Map();
    const walk = (dir) => {
        for (const name of readdirSync(dir).sort()) {
            const path = join(dir, name);
            if (statSync(path).isDirectory()) {
                walk(path);
            } else {
                out.set(relative(root, path), createHash('sha256').update(readFileSync(path)).digest('hex'));
            }
        }
    };
    walk(root);
    return out;
}

const target = join(repo, 'core/target/reproduce');

function build(label) {
    const work = mkdtempSync(join(tmpdir(), `doxland-reproduce-${label}-`));
    rmSync(target, { recursive: true, force: true });
    const env = {
        ...process.env,
        CARGO_TARGET_DIR: target,
        DOXLAND_WASM_DIR: join(work, 'wasm'),
        DOXLAND_BUILD_OUT: join(work, 'build'),
    };
    execFileSync(process.execPath, [join(web, 'resources/ts/build/wasm.mjs')], { cwd: web, env, stdio: ['ignore', 'inherit', 'inherit'] });
    execFileSync(process.execPath, [join(web, 'node_modules/vite/bin/vite.js'), 'build', '--logLevel', 'warn'], { cwd: web, env, stdio: ['ignore', 'inherit', 'inherit'] });
    return { work, wasm: files(join(work, 'wasm')), bundle: files(join(work, 'build')), digest: JSON.parse(readFileSync(join(work, 'build/integrity.json'), 'utf8')).digest };
}

function differences(a, b) {
    const out = [];
    for (const path of new Set([...a.keys(), ...b.keys()])) {
        if (a.get(path) !== b.get(path)) {
            out.push(path);
        }
    }
    return out.sort();
}

const first = build('a');
const second = build('b');
const changed = [...differences(first.wasm, second.wasm).map((path) => `wasm/${path}`), ...differences(first.bundle, second.bundle).map((path) => `build/${path}`)];
rmSync(first.work, { recursive: true, force: true });
rmSync(second.work, { recursive: true, force: true });
rmSync(target, { recursive: true, force: true });
if (changed.length > 0 || first.digest !== second.digest) {
    process.stderr.write(`the two clean builds differ:\n${changed.join('\n')}\n`);
    process.exit(1);
}
process.stdout.write(`reproducible: ${first.bundle.size} bundle files and ${first.wasm.size} wasm files identical, digest ${first.digest}\n`);
