import { createHash, createHmac, webcrypto } from 'node:crypto';
import { writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const outDir = process.argv[2] ?? dirname(fileURLToPath(import.meta.url));
const subtle = webcrypto.subtle;

const hex = (bytes) => Buffer.from(bytes).toString('hex');
const b64url = (bytes) => Buffer.from(bytes).toString('base64url');
const sha256Hex = (data) => createHash('sha256').update(data).digest('hex');
const hmac = (keyHex, data) => createHmac('sha256', Buffer.from(keyHex, 'hex')).update(data).digest();
const seq = (start, length) => Uint8Array.from({ length }, (_, i) => (start + i) & 0xff);

function write(name, value) {
    writeFileSync(join(outDir, name), `${JSON.stringify(value, null, 2)}\n`);
}

function compressV6(groups) {
    let best = { at: -1, length: 1 };
    for (let at = 0; at < 8; at += 1) {
        let length = 0;
        while (at + length < 8 && groups[at + length] === '0') {
            length += 1;
        }
        if (length > best.length) {
            best = { at, length };
        }
    }
    if (best.at < 0) {
        return groups.join(':');
    }
    return `${groups.slice(0, best.at).join(':')}::${groups.slice(best.at + best.length).join(':')}`;
}

function ipSubject(ip) {
    if (ip.startsWith('::ffff:') && ip.includes('.')) {
        return ip.slice(7);
    }
    if (ip.includes('.')) {
        return ip;
    }
    const [head, tail = ''] = ip.split('::');
    const h = head === '' ? [] : head.split(':');
    const t = tail === '' ? [] : tail.split(':');
    const groups = [...h, ...Array(8 - h.length - t.length).fill('0'), ...t].map((g) => parseInt(g, 16).toString(16));
    if (groups.slice(0, 6).join(':') === 'fc00:dead:beef:4dad:0:0') {
        return compressV6(groups);
    }
    const prefix = groups.slice(0, 4);
    while (prefix.length > 0 && prefix[prefix.length - 1] === '0') {
        prefix.pop();
    }
    return `${prefix.join(':')}::`;
}

const ipPepper = hex(seq(0x40, 32));
const ipHash = (ip) => {
    const subject = ipSubject(ip);
    return { ip, subject, ip_hash: hex(hmac(ipPepper, subject)).slice(0, 32) };
};

function canonicalQuery(raw) {
    if (raw === '') return '';
    const enc = (s) =>
        Array.from(Buffer.from(s, 'utf8'))
            .map((b) => {
                const c = String.fromCharCode(b);
                return /[A-Za-z0-9\-._~]/.test(c) ? c : `%${b.toString(16).toUpperCase().padStart(2, '0')}`;
            })
            .join('');
    const pairs = raw
        .split('&')
        .filter((p) => p !== '')
        .map((p) => {
            const i = p.indexOf('=');
            const k = decodeURIComponent(i === -1 ? p : p.slice(0, i));
            const v = decodeURIComponent(i === -1 ? '' : p.slice(i + 1));
            return [enc(k), enc(v)];
        });
    pairs.sort((a, b) => (a[0] === b[0] ? (a[1] < b[1] ? -1 : a[1] > b[1] ? 1 : 0) : a[0] < b[0] ? -1 : 1));
    return pairs.map(([k, v]) => `${k}=${v}`).join('&');
}

function hmacVectors() {
    const keys = { 'web-1': hex(seq(0x00, 32)), 'scanner-1': hex(seq(0x80, 32)) };
    const cases = [
        {
            name: 'get_with_query_anon',
            key_id: 'web-1',
            method: 'GET',
            path: '/internal/v1/archive',
            query: 'limit=50&after=AbC-_x',
            timestamp: '1793426600',
            nonce: b64url(seq(0x10, 16)),
            actor: 'anon',
            actor_name: '-',
            client_ip: '203.0.113.7',
            body: '',
        },
        {
            name: 'post_json_user',
            key_id: 'web-1',
            method: 'POST',
            path: '/internal/v1/pastes',
            query: '',
            timestamp: '1793426601',
            nonce: b64url(seq(0x20, 16)),
            actor: 'user:0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b:user',
            actor_name: 'alice_01',
            client_ip: '2001:db8:1:2::',
            body: '{"title":"hello","content":"print(1)\\n","syntax":"python","expiry":"1d","visibility":"public","burn_after_read":false,"password":null,"encrypted":false,"comments_enabled":true,"pow":null}',
        },
        {
            name: 'search_query_utf8_sorted',
            key_id: 'web-1',
            method: 'GET',
            path: '/internal/v1/search',
            query: 'q=%C5%9Fifre%20ara&limit=20&after=',
            timestamp: '1793426602',
            nonce: b64url(seq(0x30, 16)),
            actor: 'user:0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b:moderator',
            actor_name: 'mod_ayse',
            client_ip: '198.51.100.23',
            body: '',
        },
        {
            name: 'scanner_flag',
            key_id: 'scanner-1',
            method: 'POST',
            path: '/internal/v1/scanner/flags',
            query: '',
            timestamp: '1793426603',
            nonce: b64url(seq(0x50, 16)),
            actor: 'service:scanner',
            actor_name: '-',
            client_ip: '-',
            body: '{"paste_id":"Ab3dE5gH9jK1","blob_hash":"' + 'ab'.repeat(32) + '","flag_type":"secret_leak","severity":"high","detector":"secret.aws_access_key","summary":"AWS access key id","evidence":[{"line":3,"excerpt":"AKIA************MPLE"}]}',
        },
    ];
    const vectors = cases.map((c) => {
        const bodySha = sha256Hex(Buffer.from(c.body, 'utf8'));
        const canonical = [
            'DOXLAND-HMAC-SHA256',
            c.method,
            c.path,
            canonicalQuery(c.query),
            c.timestamp,
            c.nonce,
            c.key_id,
            c.actor,
            c.actor_name,
            c.client_ip,
            bodySha,
        ].join('\n');
        const signature = hex(hmac(keys[c.key_id], canonical));
        return {
            ...c,
            key_hex: keys[c.key_id],
            canonical_query: canonicalQuery(c.query),
            body_sha256: bodySha,
            canonical,
            signature,
        };
    });
    const ipCases = [
        '203.0.113.7',
        '::ffff:198.51.100.23',
        '2001:db8:1:2:aaaa:bbbb:cccc:dddd',
        '2001:db8::1',
        'fe80:0:0:0:1:2:3:4',
        'fc00:dead:beef:4dad::12:3456',
        'fc00:dead:beef:4dad:0:1:2:3',
    ].map(ipHash);
    write('hmac.json', {
        description: 'Internal API request signing (SPEC section 4) and IP hashing (SPEC section 14). Generated by docs/vectors/generate.mjs.',
        ip_pepper_hex: ipPepper,
        requests: vectors,
        ip_hashes: ipCases,
    });
}

function leadingZeroBits(digest) {
    let bits = 0;
    for (const byte of digest) {
        if (byte === 0) {
            bits += 8;
            continue;
        }
        bits += Math.clz32(byte) - 24;
        break;
    }
    return bits;
}

function powVectors() {
    const powSecret = hex(seq(0xa0, 32));
    const cases = [
        { scope: 'paste', bits: 16, exp: 1793427200, salt: b64url(seq(0x01, 16)), ip: '203.0.113.7' },
        { scope: 'report', bits: 17, exp: 1793427260, salt: b64url(seq(0x11, 16)), ip: '2001:db8:1:2:aaaa:bbbb:cccc:dddd' },
        { scope: 'register', bits: 18, exp: 1793427320, salt: b64url(seq(0x21, 16)), ip: '198.51.100.23' },
    ];
    const vectors = cases.map((c) => {
        const { subject, ip_hash: ipTag } = ipHash(c.ip);
        const macInput = `doxland-pow-v1|${c.scope}|${c.bits}|${c.exp}|${c.salt}|${ipTag}`;
        const mac = b64url(hmac(powSecret, macInput));
        const challenge = `v1.${c.scope}.${c.bits}.${c.exp}.${c.salt}.${mac}`;
        let nonce = 0;
        for (;;) {
            const digest = createHash('sha256').update(`${challenge}:${nonce}`).digest();
            if (leadingZeroBits(digest) >= c.bits) {
                return {
                    ...c,
                    ip_subject: subject,
                    ip_tag: ipTag,
                    mac_input: macInput,
                    challenge,
                    solution_nonce: String(nonce),
                    solution_digest_hex: hex(digest),
                    solution_leading_zero_bits: leadingZeroBits(digest),
                };
            }
            nonce += 1;
        }
    });
    const first = vectors[0];
    const wrongDigest = createHash('sha256').update(`${first.challenge}:${Number(first.solution_nonce) + 1}`).digest();
    write('pow.json', {
        description: 'Proof-of-work challenges and solutions (SPEC section 7). Generated by docs/vectors/generate.mjs.',
        pow_secret_hex: powSecret,
        ip_pepper_hex: ipPepper,
        valid: vectors,
        invalid: [
            { reason: 'mac_mismatch_other_ip', challenge: first.challenge, nonce: first.solution_nonce, ip: '203.0.113.8' },
            { reason: 'mac_mismatch_bits_lowered', challenge: first.challenge.replace('.16.', '.15.'), nonce: first.solution_nonce, ip: first.ip },
            { reason: 'insufficient_work', challenge: first.challenge, nonce: String(Number(first.solution_nonce) + 1), ip: first.ip, digest_hex: hex(wrongDigest), leading_zero_bits: leadingZeroBits(wrongDigest) },
            { reason: 'scope_mismatch', challenge: first.challenge, nonce: first.solution_nonce, ip: first.ip, expected_scope: 'report' },
        ],
    });
}

async function deriveKey(fragmentKey, salt, passphrase) {
    let ikm = fragmentKey;
    let kdf = 'none';
    let passBits = null;
    if (passphrase !== null) {
        kdf = 'pbkdf2-sha256-600000';
        const passKey = await subtle.importKey('raw', new TextEncoder().encode(passphrase.normalize('NFC')), 'PBKDF2', false, ['deriveBits']);
        passBits = new Uint8Array(await subtle.deriveBits({ name: 'PBKDF2', hash: 'SHA-256', salt, iterations: 600000 }, passKey, 256));
        ikm = new Uint8Array([...fragmentKey, ...passBits]);
    }
    const hkdfKey = await subtle.importKey('raw', ikm, 'HKDF', false, ['deriveBits']);
    const aesBits = new Uint8Array(
        await subtle.deriveBits({ name: 'HKDF', hash: 'SHA-256', salt, info: new TextEncoder().encode('doxland-e2e-v1:aes-256-gcm') }, hkdfKey, 256),
    );
    return { kdf, passBits, aesBits };
}

async function e2eVectors() {
    const cases = [
        { name: 'no_passphrase', key: seq(0x00, 32), salt: seq(0xc0, 16), iv: seq(0xe0, 12), passphrase: null, plaintext: 'hello, doxland\nline two\n' },
        { name: 'ascii_passphrase', key: seq(0x20, 32), salt: seq(0xd0, 16), iv: seq(0xf0, 12), passphrase: 'correct horse battery staple', plaintext: 'secret notes\n' },
        { name: 'turkish_passphrase_nfc', key: seq(0x40, 32), salt: seq(0x90, 16), iv: seq(0x70, 12), passphrase: 'şifre-ğüç', plaintext: 'gizli içerik — ünicode ✓\n' },
    ];
    const vectors = [];
    for (const c of cases) {
        const { kdf, passBits, aesBits } = await deriveKey(c.key, c.salt, c.passphrase);
        const aesKey = await subtle.importKey('raw', aesBits, 'AES-GCM', false, ['encrypt']);
        const aad = new TextEncoder().encode(`doxland-e2e:v1:${kdf}`);
        const ct = new Uint8Array(await subtle.encrypt({ name: 'AES-GCM', iv: c.iv, additionalData: aad, tagLength: 128 }, aesKey, new TextEncoder().encode(c.plaintext)));
        const envelope = JSON.stringify({ v: 1, kdf, salt: b64url(c.salt), iv: b64url(c.iv), ct: b64url(ct) });
        vectors.push({
            name: c.name,
            fragment_key_hex: hex(c.key),
            fragment: `#k=${b64url(c.key)}`,
            passphrase: c.passphrase,
            passphrase_nfc_utf8_hex: c.passphrase === null ? null : hex(new TextEncoder().encode(c.passphrase.normalize('NFC'))),
            salt_hex: hex(c.salt),
            iv_hex: hex(c.iv),
            pbkdf2_output_hex: passBits === null ? null : hex(passBits),
            aes_key_hex: hex(aesBits),
            aad: `doxland-e2e:v1:${kdf}`,
            plaintext: c.plaintext,
            envelope,
        });
    }
    write('e2e.json', {
        description: 'End-to-end encryption envelopes (SPEC section 8), produced with Node WebCrypto. Generated by docs/vectors/generate.mjs.',
        vectors,
        tamper_cases: [
            { reason: 'aad_kdf_swapped', note: 'decrypting vectors[1] with AAD doxland-e2e:v1:none must fail authentication' },
            { reason: 'ciphertext_bit_flip', note: 'flipping any bit of ct must fail authentication' },
            { reason: 'wrong_passphrase', note: 'vectors[1] with passphrase "correct horse battery stapler" must fail authentication' },
        ],
    });
}

hmacVectors();
powVectors();
await e2eVectors();
