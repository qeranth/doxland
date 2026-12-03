import { execFileSync } from 'node:child_process';
import { existsSync, mkdirSync, readdirSync, readFileSync, realpathSync, rmSync } from 'node:fs';
import { homedir } from 'node:os';
import { join, resolve } from 'node:path';

const BINDGEN_VERSION = '0.2.130';
const repo = realpathSync(resolve(import.meta.dirname, '../../../..'));
const web = join(repo, 'web');
const outRoot = resolve(web, process.env['DOXLAND_WASM_DIR'] ?? 'resources/wasm');
const targetRoot = resolve(repo, process.env['CARGO_TARGET_DIR'] ?? 'core/target');
const cargoHome = realpathSync(process.env['CARGO_HOME'] ?? join(homedir(), '.cargo'));
const rustupHome = realpathSync(process.env['RUSTUP_HOME'] ?? join(homedir(), '.rustup'));

function run(command, args, env = process.env) {
    execFileSync(command, args, { cwd: repo, env, stdio: ['ignore', 'inherit', 'inherit'] });
}

function freshDir(dir) {
    rmSync(dir, { recursive: true, force: true });
    mkdirSync(dir, { recursive: true });
}

function assertNoLocalPaths(dir) {
    const needles = [repo, homedir(), cargoHome, rustupHome].map((path) => Buffer.from(path));
    for (const name of readdirSync(dir)) {
        const bytes = readFileSync(join(dir, name));
        if (needles.some((needle) => bytes.includes(needle))) {
            throw new Error(`local paths leaked into ${name}`);
        }
    }
}

function assertBindgen() {
    const version = execFileSync('wasm-bindgen', ['--version'], { encoding: 'utf8' }).trim();
    if (version !== `wasm-bindgen ${BINDGEN_VERSION}`) {
        throw new Error(`wasm-bindgen ${BINDGEN_VERSION} is required, found "${version}" (cargo install wasm-bindgen-cli --version ${BINDGEN_VERSION} --locked)`);
    }
}

function buildE2e() {
    const out = join(outRoot, 'e2e');
    freshDir(out);
    run('bash', [join(repo, 'core/crates/doxland-e2e/build-wasm.sh'), out], { ...process.env, CARGO_TARGET_DIR: targetRoot });
    assertNoLocalPaths(out);
}

function buildCrate(crate, stem, extraEnv) {
    const out = join(outRoot, stem);
    freshDir(out);
    const target = join(targetRoot, `wasm-reproducible-${stem}`);
    const env = {
        ...process.env,
        ...extraEnv,
        CARGO_TARGET_DIR: target,
        RUSTFLAGS: `--remap-path-prefix=${cargoHome}=/cargo --remap-path-prefix=${rustupHome}=/rustup --remap-path-prefix=${repo}=/doxland`,
    };
    run(
        'cargo',
        ['rustc', '--manifest-path', join(repo, 'core/Cargo.toml'), '--locked', '--release', '--target', 'wasm32-unknown-unknown', '-p', crate, '--no-default-features', '--features', 'wasm', '--lib', '--crate-type', 'cdylib'],
        env,
    );
    run('wasm-bindgen', ['--target', 'web', '--out-dir', out, join(target, `wasm32-unknown-unknown/release/${crate.replaceAll('-', '_')}.wasm`)]);
    assertNoLocalPaths(out);
}

function buildMedia() {
    const out = join(outRoot, 'media');
    freshDir(out);
    run('bash', [join(repo, 'core/crates/doxland-media/build-wasm.sh'), out], { ...process.env, CARGO_TARGET_DIR: targetRoot });
    const names = readdirSync(out);
    if (names.length !== 1 || names[0] !== 'doxland_media.wasm') {
        throw new Error(`the media build wrote ${names.join(', ')} instead of doxland_media.wasm`);
    }
    assertNoLocalPaths(out);
}

function buildMessages() {
    const out = join(outRoot, 'messages');
    freshDir(out);
    const script = join(repo, 'core/crates/doxland-messages/build-wasm.sh');
    if (!existsSync(script)) {
        return;
    }
    run('bash', [script, out], { ...process.env, CARGO_TARGET_DIR: targetRoot });
    const names = readdirSync(out).sort();
    if (names.join(',') !== 'doxland_messages.js,doxland_messages_bg.wasm') {
        throw new Error(`the messages build wrote ${names.join(', ')} instead of doxland_messages.js and doxland_messages_bg.wasm`);
    }
    assertNoLocalPaths(out);
}

assertBindgen();
buildE2e();
buildMedia();
buildMessages();
buildCrate('doxland-text', 'text', {});
buildCrate('doxland-intel', 'intel', { CARGO_PROFILE_RELEASE_OPT_LEVEL: 's' });
