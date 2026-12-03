import hashlib
import json
import struct
import sys
from pathlib import Path

from cryptography.exceptions import InvalidSignature, InvalidTag
from cryptography.hazmat.primitives import hashes, padding
from cryptography.hazmat.primitives import hmac as chmac
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey, Ed25519PublicKey
from cryptography.hazmat.primitives.asymmetric.x25519 import X25519PrivateKey, X25519PublicKey
from cryptography.hazmat.primitives.ciphers import Cipher, algorithms, modes
from cryptography.hazmat.primitives.ciphers.aead import AESGCM, ChaCha20Poly1305
from cryptography.hazmat.primitives.kdf.hkdf import HKDF, HKDFExpand
from cryptography.hazmat.primitives.serialization import Encoding, PublicFormat

RFC9180_A2 = {
    'info': '4f6465206f6e2061204772656369616e2055726e',
    'skRm': '8057991eef8f1f1af18f4a9491d16a1ce333f695d4db8e38da75975c4478e0fb',
    'pkRm': '4310ee97d88cc1f088a5576c77ab0cf5c3ac797f3d95139c6c84b5429c59662a',
    'enc': '1afa08d3dec047a643885163f1180476fa7ddb54c6a8029ea33f95796bf2ac4a',
    'shared_secret': '0bbe78490412b4bbea4812666f7916932b828bba79942424abb65244930d69a7',
    'key_schedule_context': '00431df6cd95e11ff49d7013563baf7f11588c75a6611ee2a4404a49306ae4cfc5b69c5718a60cc5876c358d3f7fc31ddb598503f67be58ea1e798c0bb19eb9796',
    'secret': '5b9cd775e64b437a2335cf499361b2e0d5e444d5cb41a8a53336d8fe402282c6',
    'key': 'ad2744de8e17f4ebba575b3f5f5a8fa1f69c2a07f6e7500bc60ca6e3e3ec1c91',
    'base_nonce': '5c4d98150661b848853b547f',
    'aad': '436f756e742d30',
    'ct': '1c5250d8034ec2b784ba2cfd69dbdb8af406cfe3ff938e131f0def8c8b60b4db21993c62ce81883d2dd1b51a28',
    'pt': '4265617574792069732074727574682c20747275746820626561757479',
}


class Mismatch(Exception):
    pass


class Refused(Exception):
    pass


def check(name, ok):
    if not ok:
        raise Mismatch(name)
    print(f'ok {name}')


def h(text):
    return bytes.fromhex(text)


def u16(value):
    return struct.pack('>H', value)


def u32(value):
    return struct.pack('>I', value)


def u64(value):
    return struct.pack('>Q', value)


def sha256(*parts):
    digest = hashlib.sha256()
    for part in parts:
        digest.update(part)
    return digest.digest()


def sha512(*parts):
    digest = hashlib.sha512()
    for part in parts:
        digest.update(part)
    return digest.digest()


def hmac256(key, *parts):
    mac = chmac.HMAC(key, hashes.SHA256())
    for part in parts:
        mac.update(part)
    return mac.finalize()


def hkdf(ikm, salt, info, length=32):
    return HKDF(algorithm=hashes.SHA256(), length=length, salt=salt, info=info).derive(ikm)


def hkdf_extract(salt, ikm):
    return hmac256(salt if salt else b'\0' * 32, ikm)


def hkdf_expand(prk, info, length):
    return HKDFExpand(algorithm=hashes.SHA256(), length=length, info=info).derive(prk)


def label(prefix, name):
    return prefix + name.encode() + b'\0'


def t_d(name):
    return label(b'doxland-dm-v1 ', name)


def t_c(name):
    return label(b'doxland-crew-v1 ', name)


def t_a(name):
    return label(b'doxland-account-v1 ', name)


def t_g(name):
    return label(b'doxland-group-v1 ', name)


def t_e(name):
    return label(b'doxland-e2e-v2 ', name)


def synth(text):
    return sha256(b'doxland messages-v1 vector ', text.encode())


def synth_id(text):
    return synth(text)[:16]


def ed_public(seed):
    return Ed25519PrivateKey.from_private_bytes(seed).public_key().public_bytes(Encoding.Raw, PublicFormat.Raw)


def ed_sign(seed, message):
    return Ed25519PrivateKey.from_private_bytes(seed).sign(message)


def ed_verify(public, message, signature):
    try:
        Ed25519PublicKey.from_public_bytes(public).verify(signature, message)
        return True
    except (InvalidSignature, ValueError):
        return False


def x_public(secret):
    return X25519PrivateKey.from_private_bytes(secret).public_key().public_bytes(Encoding.Raw, PublicFormat.Raw)


def x_dh(secret, public):
    out = X25519PrivateKey.from_private_bytes(secret).exchange(X25519PublicKey.from_public_bytes(public))
    if out == b'\0' * 32:
        raise Refused('non-contributory')
    return out


def aes_gcm(key, nonce, aad, plaintext):
    return AESGCM(key).encrypt(nonce, plaintext, aad)


def aes_gcm_open(key, nonce, aad, sealed):
    try:
        return AESGCM(key).decrypt(nonce, sealed, aad)
    except InvalidTag as error:
        raise Refused('aead') from error


def cbc_encrypt(key, iv, plaintext):
    padder = padding.PKCS7(128).padder()
    padded = padder.update(plaintext) + padder.finalize()
    encryptor = Cipher(algorithms.AES(key), modes.CBC(iv)).encryptor()
    return encryptor.update(padded) + encryptor.finalize()


def cbc_decrypt(key, iv, ciphertext):
    decryptor = Cipher(algorithms.AES(key), modes.CBC(iv)).decryptor()
    padded = decryptor.update(ciphertext) + decryptor.finalize()
    unpadder = padding.PKCS7(128).unpadder()
    try:
        return unpadder.update(padded) + unpadder.finalize()
    except ValueError as error:
        raise Refused('padding') from error


def padme(length):
    if length < 2:
        return length
    exponent = length.bit_length() - 1
    significant = exponent.bit_length()
    low = exponent - significant
    mask = (1 << low) - 1
    return (length + mask) & ~mask


def pad_record(fk, record):
    inner = fk + record
    total = padme(max(len(inner) + 4, 256))
    return u32(len(inner)) + inner + b'\0' * (total - 4 - len(inner))


def unpad_record(plaintext):
    if not 256 <= len(plaintext) <= 21504:
        raise Refused('plaintext size')
    inner_len = struct.unpack('>I', plaintext[:4])[0]
    if inner_len <= 32 or padme(max(inner_len + 4, 256)) != len(plaintext):
        raise Refused('plaintext length')
    if any(plaintext[4 + inner_len:]) or not any(plaintext[4:36]):
        raise Refused('plaintext padding')
    return plaintext[4:36], plaintext[36:4 + inner_len]


class Reader:
    def __init__(self, data):
        self.data = data
        self.at = 0

    def take(self, length):
        if self.at + length > len(self.data):
            raise Refused('truncated')
        out = self.data[self.at:self.at + length]
        self.at += length
        return out

    def u8(self):
        return self.take(1)[0]

    def u16(self):
        return struct.unpack('>H', self.take(2))[0]

    def u32(self):
        return struct.unpack('>I', self.take(4))[0]

    def u64(self):
        return struct.unpack('>Q', self.take(8))[0]

    def done(self):
        if self.at != len(self.data):
            raise Refused('trailing')


TRIMMED = set('\u0009\u000a\u000b\u000c\u000d \u0085      　') | {chr(c) for c in range(0x2000, 0x200B)}
BIDI = {'؜', '‎', '‏'} | {chr(c) for c in range(0x202A, 0x202F)} | {chr(c) for c in range(0x2066, 0x206A)}


def control(char):
    code = ord(char)
    return code <= 0x1F or 0x7F <= code <= 0x9F


def text_ok(text, minimum, chars, size, line_breaks=True):
    if text and (text[0] in TRIMMED or text[-1] in TRIMMED):
        return False
    if len(text.encode()) > size or not minimum <= len(text) <= chars:
        return False
    for char in text:
        if char in BIDI or (control(char) and char not in '\t\n\r'):
            return False
        if not line_breaks and char in '\n\r\u000b\u000c\u0085  ':
            return False
    return True


def read_photo_set(reader, maximum):
    root = reader.take(32)
    count = reader.u8()
    if not 1 <= count <= maximum or not any(root):
        raise Refused('photo count')
    entries = []
    for _ in range(count):
        att_id = reader.take(16)
        content_type = reader.u8()
        width = reader.u16()
        height = reader.u16()
        mask = reader.u8()
        if mask & 0xF0 or not mask & 0x02 or content_type not in (1, 2) or not any(att_id):
            raise Refused('photo entry')
        if not (1 <= width <= 16384 and 1 <= height <= 16384):
            raise Refused('photo size')
        variants = []
        for variant in range(4):
            if mask & (1 << variant):
                vw, vh, body, envelope_id = reader.u16(), reader.u16(), reader.u32(), reader.take(32)
                edge = [320, 1600, 4096, 800][variant]
                cap = [262144, 4194304, 12582912, 1048576][variant]
                if not (1 <= vw <= 4096 and 1 <= vh <= 4096 and max(vw, vh) <= edge and 4096 <= body <= cap and padme(body) == body):
                    raise Refused('variant')
                variants.append((variant, vw, vh, body, envelope_id))
        alt = reader.take(reader.u16()).decode()
        if not text_ok(alt, 0, 280, 1024):
            raise Refused('alt')
        entries.append((att_id, content_type, width, height, variants, alt))
    if len({entry[0] for entry in entries}) != len(entries):
        raise Refused('duplicate att_id')
    return root, entries


def encode_photo_set(root, entries):
    out = root + bytes([len(entries)])
    for att_id, content_type, width, height, variants, alt in entries:
        mask = sum(1 << variant[0] for variant in variants)
        out += att_id + bytes([content_type]) + u16(width) + u16(height) + bytes([mask])
        for _, vw, vh, body, envelope_id in variants:
            out += u16(vw) + u16(vh) + u32(body) + envelope_id
        out += u16(len(alt.encode())) + alt.encode()
    return out


def read_body(reader, photos):
    text = reader.take(reader.u16()).decode()
    set_ = read_photo_set(reader, 4) if photos else None
    reader.done()
    if not text_ok(text, 0 if photos else 1, 4000, 16000):
        raise Refused('text')
    return text, set_


def encode_body(text, set_):
    out = u16(len(text.encode())) + text.encode()
    if set_ is not None:
        out += encode_photo_set(*set_)
    return out


def parse_dm_record(record):
    reader = Reader(record)
    kind = reader.u8()
    if kind not in (1, 2):
        raise Refused('kind')
    message_id, from_user, to_user, sent_at = reader.take(16), reader.take(16), reader.take(16), reader.u64()
    text, set_ = read_body(reader, kind == 2)
    return kind, message_id, from_user, to_user, sent_at, text, set_


def parse_group_record(record):
    reader = Reader(record)
    kind = reader.u8()
    if kind not in (0x21, 0x22):
        raise Refused('group kind')
    message_id, from_user, group, epoch, sent_at = reader.take(16), reader.take(16), reader.take(16), reader.u32(), reader.u64()
    text, set_ = read_body(reader, kind == 0x22)
    if epoch == 0:
        raise Refused('epoch')
    return kind, message_id, from_user, group, epoch, sent_at, text, set_


def fingerprint(user, aik):
    digest = sha512(t_d('fingerprint'), user, aik)
    return ''.join(f'{int.from_bytes(digest[5 * i:5 * i + 5], "big") % 100000:05d}' for i in range(6))


def identities(vectors):
    for case in vectors['identity']['cases']:
        user, version, plain = h(case['user']), case['aik_version'], h(case['plaintext'])
        aik, aek = ed_public(plain[:32]), x_public(plain[32:])
        check(f"identity {case['name']} keys", aik == h(case['aik_pub']) and aek == h(case['aek_pub']))
        info = t_a('dm-identity') + u32(version)
        k_aik = hkdf(h(case['vk']), user, info)
        aad = b'AKI1\x01' + user + u32(version) + aik + aek
        check(f"identity {case['name']} key", k_aik == h(case['k_aik']) and info == h(case['info']) and aad == h(case['aad']))
        nonce = h(case['nonce'])
        aki1 = b'AKI1\x01' + u32(version) + nonce + aes_gcm(k_aik, nonce, aad, plain)
        check(f"identity {case['name']} AKI1", aki1 == h(case['aki1']))
        body = b'DXID\x01' + user + u32(version) + aik + aek
        check(f"identity {case['name']} DXID", body + ed_sign(plain[:32], t_d('identity') + body) == h(case['dxid']))
        check(f"identity {case['name']} fingerprint", fingerprint(user, aik) == case['fingerprint'])
    safety = vectors['identity']['safety_number']
    pairs = sorted([(h(safety['user_a']), h(safety['aik_a'])), (h(safety['user_b']), h(safety['aik_b']))])
    check('safety number', ''.join(fingerprint(*pair) for pair in pairs) == safety['number'])


def rosters(vectors):
    bob_seed = synth('bob aik seed')
    for count, case in enumerate(vectors['rosters'], start=1):
        devices = sorted(
            (synth_id(f'bob device {i}'), synth(f'bob device {i} ik'), ed_public(synth(f'bob device {i} signing')), 20400 + i)
            for i in range(1, count + 1)
        )
        body = b'DXRL\x01' + synth_id('bob user') + u32(1) + u64(count) + bytes([count])
        body += b''.join(device + ik + sk + u32(day) for device, ik, sk, day in devices)
        check(f'roster {count} body', body == h(case['body']))
        check(f'roster {count} signature', body + ed_sign(bob_seed, t_d('roster') + body) == h(case['signed']))


def prekeys(vectors):
    for case in vectors['prekeys']:
        name = 'one-time' if case['kind'] == 1 else 'fallback'
        key = synth(f'bob device 1 {name} key')
        message = t_d('prekey') + h(case['user']) + h(case['device']) + bytes([case['kind']]) + key
        signed = b'DXOK\x01' + bytes([case['kind']]) + key + ed_sign(synth('bob device 1 signing'), message)
        check(f'prekey {name}', signed == h(case['signed']) and ed_public(synth('bob device 1 signing')) == h(case['sk']))


def records(vectors):
    alice, bob = synth_id('alice user'), synth_id('bob user')
    for index, case in enumerate(vectors['records'], start=1):
        text = case['text']
        record = b'\x01' + synth_id(f'message {index}') + alice + bob + u64(1793400000000 + index) + encode_body(text, None)
        fk = synth(f'record {index} fk')
        check(f"record {case['name']}", record == h(case['record']) and fk == h(case['fk']))
        check(f"record {case['name']} padding", pad_record(fk, record) == h(case['plaintext']))
        check(f"record {case['name']} commitment", hmac256(fk, t_d('frank'), record) == h(case['c_f']))
        check(f"record {case['name']} parse", parse_dm_record(record)[5] == text)
    for case in vectors['envelopes']:
        olm = h(case['olm'])
        dxdm = b'DXDM\x01' + bytes([case['olm_type']]) + h(case['sender_device']) + u32(len(olm)) + olm
        check(f"envelope type {case['olm_type']}", dxdm == h(case['dxdm']))
    frank = vectors['franking']
    c_f = hmac256(h(frank['fk']), t_d('frank'), h(frank['record']))
    tag = hmac256(
        h(frank['k_frank']), t_d('report-tag'), c_f, h(frank['sender_user']), h(frank['sender_device']),
        h(frank['recipient_user']), h(frank['recipient_device']), h(frank['conversation']), u64(frank['seq']), u64(frank['minute']),
    )
    check('franking', c_f == h(frank['c_f']) and tag == h(frank['rt']))
    for case in vectors['store']:
        prefix = t_a('dm-store') + h(case['user'])
        tail = case['store'].encode() + b'\0' + case['record'].encode() + b'\0'
        check(f"store {case['store']} info", prefix + tail == h(case['info']))
        check(f"store {case['store']} aad", prefix + h(case['device']) + tail + u64(case['version']) == h(case['aad']))


class Log:
    def __init__(self, kind, log_id):
        self.kind = kind
        self.magic = b'DXCL' if kind == 'crew' else b'DXGL'
        self.label = t_c('log') if kind == 'crew' else t_g('log')
        self.admins_max = 5 if kind == 'crew' else 10
        self.id = log_id
        self.next_seq = 0
        self.head = b'\0' * 32
        self.minute = 0
        self.members = {}
        self.joined = {}
        self.changes = []
        self.deleted_at = None

    def copy(self):
        other = Log(self.kind, self.id)
        other.next_seq, other.head, other.minute = self.next_seq, self.head, self.minute
        other.members, other.joined = dict(self.members), dict(self.joined)
        other.changes, other.deleted_at = list(self.changes), self.deleted_at
        return other

    def role(self, user):
        return self.members.get(user, (0,))[0]

    def owner(self):
        return next((user for user, member in self.members.items() if member[0] == 3), None)

    def successor(self):
        owner = self.owner()
        for role in (2, 1):
            candidates = [user for user, member in self.members.items() if user != owner and member[0] == role]
            if candidates:
                return min(candidates, key=lambda user: (self.joined.get(user, 1 << 64), user))
        return None

    def apply(self, entry):
        if len(entry) != 231 or entry[:4] != self.magic or entry[4] != 1:
            raise Refused('log framing')
        log_id, seq, prev, minute = entry[5:21], struct.unpack('>Q', entry[21:29])[0], entry[29:61], struct.unpack('>I', entry[61:65])[0]
        actor, action, subject = entry[65:81], entry[81], entry[82:98]
        aik, aek, version, role = entry[98:130], entry[130:162], struct.unpack('>I', entry[162:166])[0], entry[166]
        signature = entry[167:]
        pins = action in (1, 2, 6)
        roles = {1: (3,), 2: (1,), 3: (0,), 4: (1, 2), 5: (3,), 6: (0,), 7: (0,), 8: (3,)}
        if action not in roles or role not in roles[action] or role > 3:
            raise Refused('action or role')
        if pins and (version == 0 or not any(aek) or not any(aik)):
            raise Refused('keys')
        if not pins and (any(aik) or any(aek) or version):
            raise Refused('stray keys')
        if (seq == 0) != (not any(prev)) or (seq == 0) != (action == 1) or seq >= 20000:
            raise Refused('chain shape')
        if action in (1, 7) and actor != subject or action in (5, 8) and actor == subject:
            raise Refused('parties')
        if not any(log_id) or not any(actor) or not any(subject):
            raise Refused('zero ids')
        if self.deleted_at is not None or log_id != self.id or seq != self.next_seq or minute < self.minute:
            raise Refused('position')
        if seq and prev != self.head:
            raise Refused('prev')
        actor_role, subject_role = self.role(actor), self.role(subject)
        allowed = {
            1: actor == subject,
            2: actor_role >= 2 and subject_role == 0,
            3: subject_role not in (0, 3) and (actor == subject or actor_role > subject_role),
            4: actor_role == 3 and subject_role not in (0, 3),
            5: actor_role == 3 and subject_role != 0,
            6: subject in self.members and version > self.members[subject][3] and (
                (actor != subject and actor_role >= 2)
                or (actor == subject and not any(user != subject and member[0] >= 2 for user, member in self.members.items()))
            ),
            7: actor_role == 3 and actor == subject,
            8: subject_role == 3 and actor != subject and self.successor() == actor,
        }[action]
        if not allowed:
            raise Refused('rules')
        signer = aik if action == 1 else self.members.get(actor, (0, None))[1]
        if signer is None or not ed_verify(signer, self.label + entry[:167], signature):
            raise Refused('signature')
        before = dict(self.members)
        if action in (1, 2):
            self.members[subject] = (role, aik, aek, version)
            self.joined[subject] = seq
        elif action == 3:
            self.members.pop(subject, None)
            self.joined.pop(subject, None)
        elif action == 4:
            member = self.members[subject]
            self.members[subject] = (role,) + member[1:]
        elif action == 5:
            self.members[subject] = (3,) + self.members[subject][1:]
            self.members[actor] = (2,) + self.members[actor][1:]
        elif action == 6:
            self.members[subject] = (self.members[subject][0], aik, aek, version)
        elif action == 7:
            self.deleted_at = seq
        else:
            self.members.pop(subject, None)
            self.joined.pop(subject, None)
            self.members[actor] = (3,) + self.members[actor][1:]
        admins = sum(1 for member in self.members.values() if member[0] == 2)
        owners = sum(1 for member in self.members.values() if member[0] == 3)
        if len(self.members) > 100 or admins > self.admins_max or owners != 1:
            raise Refused('caps')
        for user in (actor, subject):
            if before.get(user) != self.members.get(user) and not any(change[0] == seq and change[1] == user for change in self.changes):
                self.changes.append((seq, user, self.members.get(user)))
        self.head = sha256(self.label, entry)
        self.next_seq += 1
        self.minute = minute
        return action, actor, subject

    def snapshot(self, seq):
        members, joined = {}, {}
        for change_seq, user, member in self.changes:
            if change_seq > seq:
                break
            if member is None:
                members.pop(user, None)
                joined.pop(user, None)
            else:
                if user not in members:
                    joined[user] = change_seq
                members[user] = member
        return members, joined

    def body(self):
        out = self.id + u64(self.next_seq) + self.head + u32(self.minute)
        out += u64(0 if self.deleted_at is None else self.deleted_at + 1) + bytes([len(self.members)])
        for user in sorted(self.members):
            role, aik, aek, version = self.members[user]
            out += user + bytes([role]) + aik + aek + u32(version)
        out += u32(len(self.changes))
        for seq, user, member in self.changes:
            out += u64(seq) + user
            out += b'\0' * 69 if member is None else bytes([member[0]]) + member[1] + member[2] + u32(member[3])
        return out


def checkpoint_dxck(log):
    return b'DXCK\x01' + log.body()


def crews(vectors):
    section = vectors['crews']
    people = {person['name']: person for person in section['people']}
    seeds = {h(person['user']): h(person['plaintext'])[:32] for person in section['people']}
    crew = h(section['crew'])
    log = Log('crew', crew)
    for seq, item in enumerate(section['log']):
        entry = h(item['entry'])
        actor = h(people[item['actor']]['user'])
        check(f'crew entry {seq} signature', entry[167:] == ed_sign(seeds[actor], t_c('log') + entry[:167]))
        log.apply(entry)
        check(f'crew entry {seq} hash', log.head == h(item['hash']))
        if seq == section['checkpoint_seq']:
            check('crew checkpoint', checkpoint_dxck(log) == h(section['checkpoint']))
    check('crew final checkpoint', checkpoint_dxck(log) == h(section['final_checkpoint']))
    previous = None
    for epoch in section['epochs']:
        number, cck = epoch['epoch'], h(epoch['cck'])
        kid = hkdf(cck, crew, t_c('kid') + u32(number), 16)
        record = h(epoch['record'])
        body = b'DXCE\x01' + crew + u32(number) + kid + u64(epoch['log_seq']) + bytes([1 if previous else 0]) + h(people[epoch['rotator']]['user'])
        check(f'crew epoch {number}', kid == h(epoch['kid']) and record == body + ed_sign(seeds[h(people[epoch['rotator']]['user'])], t_c('epoch') + body))
        if previous:
            nonce = synth(f'link {number}')[:12]
            link = nonce + aes_gcm(hkdf(cck, crew, t_c('link') + u32(number)), nonce, b'CKL1' + crew + u32(number), previous)
            check(f'crew link {number}', link == h(epoch['link']))
        previous = cck
    renewed = h(section['owner_renewed_plaintext'])
    for grant in section['grants']:
        epoch = section['epochs'][grant['epoch'] - 1]
        secret = renewed[32:] if grant['recipient_aik_version'] == 2 else h(people[grant['recipient']]['plaintext'])[32:]
        recipient = h(grant['recipient_user'])
        info = t_c('grant') + crew + u32(grant['epoch']) + recipient + u32(grant['recipient_aik_version'])
        aad = b'CKG1\x01' + crew + u32(grant['epoch']) + recipient + h(epoch['kid'])
        sealed = h(grant['grant'])
        check(f"grant {grant['epoch']} {grant['recipient']} framing", sealed[:9] == b'CKG1\x01' + u32(grant['epoch']) and len(sealed) == 89)
        opened = hpke_open(secret, sealed[9:41], info, aad, sealed[41:])
        check(f"grant {grant['epoch']} {grant['recipient']}", opened == h(epoch['cck']) and x_public(secret) == h(grant['recipient_aek']))
    for key in section['keys']:
        epoch = section['epochs'][key['epoch'] - 1]
        user, number = h(key['user']), key['epoch']
        k_ck = hkdf(h(key['vk']), user, t_a('crew') + crew + u32(number))
        aad = b'AKC1\x01' + user + crew + u32(number) + h(epoch['kid'])
        nonce = h(key['nonce'])
        akc1 = b'AKC1\x01' + u32(number) + nonce + aes_gcm(k_ck, nonce, aad, h(epoch['cck']))
        check(f'akc1 {number}', k_ck == h(key['k_ck']) and aad == h(key['aad']) and akc1 == h(key['akc1']))
    for entry in section['entries']:
        epoch = section['epochs'][entry['epoch'] - 1]
        number, root = entry['epoch'], h(entry['root'])
        title = entry['title'].encode()
        title_record = u16(len(title)) + title + b'\0' * (510 - len(title))
        record = b'\x01' + h(entry['key']) + u32(entry['revision']) + title_record
        k_cp = hkdf(h(epoch['cck']), crew, t_c('paste') + root + u32(number))
        aad = b'CPE1\x01' + crew + root + u32(number)
        nonce = h(entry['nonce'])
        cpe1 = b'CPE1\x01' + u32(number) + nonce + aes_gcm(k_cp, nonce, aad, record)
        check(f'cpe1 {number}', record == h(entry['record']) and aad == h(entry['aad']) and cpe1 == h(entry['cpe1']))


def labeled_extract(suite, salt, name, ikm):
    return hkdf_extract(salt, b'HPKE-v1' + suite + name + ikm)


def labeled_expand(suite, prk, name, info, length):
    return hkdf_expand(prk, u16(length) + b'HPKE-v1' + suite + name + info, length)


def hpke_schedule(shared_secret, info):
    suite = b'HPKE' + u16(0x20) + u16(1) + u16(3)
    psk_id_hash = labeled_extract(suite, b'', b'psk_id_hash', b'')
    info_hash = labeled_extract(suite, b'', b'info_hash', info)
    context = b'\x00' + psk_id_hash + info_hash
    secret = labeled_extract(suite, shared_secret, b'secret', b'')
    key = labeled_expand(suite, secret, b'key', context, 32)
    nonce = labeled_expand(suite, secret, b'base_nonce', context, 12)
    return context, secret, key, nonce


def hpke_decap(secret, enc):
    suite = b'KEM' + u16(0x20)
    dh = x_dh(secret, enc)
    context = enc + x_public(secret)
    prk = labeled_extract(suite, b'', b'eae_prk', dh)
    return labeled_expand(suite, prk, b'shared_secret', context, 32)


def hpke_open(secret, enc, info, aad, ciphertext):
    shared = hpke_decap(secret, enc)
    _, _, key, nonce = hpke_schedule(shared, info)
    try:
        return ChaCha20Poly1305(key).decrypt(nonce, ciphertext, aad)
    except InvalidTag as error:
        raise Refused('hpke') from error


def rfc9180():
    case = {name: h(value) for name, value in RFC9180_A2.items()}
    check('rfc 9180 A.2 public key', x_public(case['skRm']) == case['pkRm'])
    shared = hpke_decap(case['skRm'], case['enc'])
    context, secret, key, nonce = hpke_schedule(shared, case['info'])
    check('rfc 9180 A.2 schedule', (shared, context, secret, key, nonce) == (case['shared_secret'], case['key_schedule_context'], case['secret'], case['key'], case['base_nonce']))
    check('rfc 9180 A.2 open', hpke_open(case['skRm'], case['enc'], case['info'], case['aad'], case['ct']) == case['pt'])


def varint(value):
    out = b''
    while True:
        byte = value & 0x7F
        value >>= 7
        if value:
            out += bytes([byte | 0x80])
        else:
            return out + bytes([byte])


def read_varint(data, at):
    value, shift = 0, 0
    while True:
        if at >= len(data) or shift > 63:
            raise Refused('varint')
        byte = data[at]
        at += 1
        value |= (byte & 0x7F) << shift
        shift += 7
        if not byte & 0x80:
            return value, at


def fields(data):
    out, at = {}, 0
    while at < len(data):
        key, at = read_varint(data, at)
        tag, wire = key >> 3, key & 7
        if wire == 0:
            value, at = read_varint(data, at)
        elif wire == 2:
            length, at = read_varint(data, at)
            if at + length > len(data):
                raise Refused('field length')
            value, at = data[at:at + length], at + length
        else:
            raise Refused('wire type')
        if tag in out:
            raise Refused('repeated field')
        out[tag] = value
    return out


def olm_keys(message_key):
    expanded = hkdf(message_key, b'\0', b'OLM_KEYS', 80)
    return expanded[:32], expanded[32:64], expanded[64:]


def chain_at(chain, index):
    for _ in range(index):
        chain = hmac256(chain, b'\x02')
    return chain


def olm_normal_open(message, chain_key):
    if message[0] != 3:
        raise Refused('olm version')
    body, mac = message[:-8], message[-8:]
    parsed = fields(body[1:])
    if set(parsed) != {1, 2, 4}:
        raise Refused('olm fields')
    if body != b'\x03' + b'\x0a' + varint(len(parsed[1])) + parsed[1] + b'\x10' + varint(parsed[2]) + b'\x22' + varint(len(parsed[4])) + parsed[4]:
        raise Refused('olm canonical')
    message_key = hmac256(chain_at(chain_key, parsed[2]), b'\x01')
    aes_key, mac_key, iv = olm_keys(message_key)
    if hmac256(mac_key, body)[:8] != mac:
        raise Refused('olm mac')
    return parsed[1], cbc_decrypt(aes_key, iv, parsed[4])


def olm_prekey_open(message, identity_secret, one_time_secret):
    if message[0] != 3:
        raise Refused('olm version')
    parsed = fields(message[1:])
    if set(parsed) != {1, 2, 3, 4}:
        raise Refused('pre-key fields')
    one_time, base, identity, inner = parsed[1], parsed[2], parsed[3], parsed[4]
    if one_time != x_public(one_time_secret):
        raise Refused('one-time key')
    shared = x_dh(one_time_secret, identity) + x_dh(identity_secret, base) + x_dh(one_time_secret, base)
    expanded = hkdf(shared, b'\0', b'OLM_ROOT', 64)
    root, chain = expanded[:32], expanded[32:]
    ratchet, plaintext = olm_normal_open(inner, chain)
    return identity, root, ratchet, plaintext


def olm_reply_open(message, root, own_ratchet_secret):
    ratchet = fields(message[1:-8])[1]
    expanded = hkdf(x_dh(own_ratchet_secret, ratchet), root, b'OLM_RATCHET', 64)
    return olm_normal_open(message, expanded[32:])[1]


def olm(vectors):
    section = vectors['olm']
    secrets = section['secrets']
    bob_identity = h(secrets['bob']['identity_secret'])
    one_time = [h(key['secret']) for key in secrets['bob']['one_time']]
    check('olm alice identity', x_public(h(secrets['alice']['identity_secret'])) == h(section['alice_ik']))
    check('olm bob identity', x_public(bob_identity) == h(section['bob_ik']))
    check('olm bob signing key', ed_public(h(secrets['bob']['signing_seed'])) == h(section['bob_sk']))
    for key in secrets['bob']['one_time']:
        check(f"olm one-time key {key['id']}", x_public(h(key['secret'])) == h(key['public']))
    prekey = h(section['bob_prekey'])
    message = t_d('prekey') + h(section['bob_user']) + h(section['bob_device']) + b'\x01' + prekey[6:38]
    check('olm signed one-time key', prekey[:6] == b'DXOK\x01\x01' and prekey[6:38] == one_time_public(one_time[0]) and ed_verify(h(section['bob_sk']), message, prekey[38:]))
    root = None
    for item in section['messages']:
        identity, root, _, plaintext = olm_prekey_open(h(item['olm']), bob_identity, one_time[0])
        check(f"olm message {item['index']}", identity == h(section['alice_ik']) and plaintext == h(item['plaintext']))
        check(f"olm message {item['index']} record", unpad_record(plaintext)[1] == h(item['record']))
    alice_ratchet = h(secrets['alice_ratchet_secret'])
    for item in section['replies']:
        plaintext = olm_reply_open(h(item['olm']), root, alice_ratchet)
        check(f"olm reply {item['index']}", plaintext == h(item['plaintext']))
    changed = bytearray(h(section['replies'][0]['olm']))
    changed[-1] ^= 1
    check('olm changed reply refused', refused(lambda: olm_reply_open(bytes(changed), root, alice_ratchet)))
    check('olm wrong one-time key refused', refused(lambda: olm_prekey_open(h(section['messages'][0]['olm']), bob_identity, one_time[1])))
    group = section['group']
    share = group['share']
    identity, group_root, _, plaintext = olm_prekey_open(h(share['olm']), bob_identity, one_time[1])
    check('olm group share', identity == h(section['alice_ik']) and plaintext == h(share['plaintext']))
    check('olm group share framing', h(share['dxgk']) == b'DXGK\x01' + bytes([share['olm_type']]) + h(section['alice_device']) + h(vectors['group_log']['group']) + u32(len(h(share['olm']))) + h(share['olm']))
    reply = olm_reply_open(h(group['reply']['olm']), group_root, h(secrets['alice_group_ratchet_secret']))
    check('olm group reply', reply == h(group['reply']['plaintext']))
    check('olm group control plaintexts', control_record(h(share['plaintext']))[0] == 0x10 and control_record(reply)[0] == 0x10)


def one_time_public(secret):
    return x_public(secret)


def refused(run):
    try:
        run()
    except (Refused, InvalidTag, InvalidSignature, ValueError, KeyError, IndexError, UnicodeDecodeError, struct.error):
        return True
    return False


def control_record(plaintext):
    length = struct.unpack('>I', plaintext[:4])[0]
    record = plaintext[4:4 + length]
    expected = {0x10: 512, 0x13: 2048}.get(record[:1][0] if record else -1)
    if expected != len(plaintext) or any(plaintext[4 + length:]):
        raise Refused('control padding')
    return record


def negatives(vectors):
    for case in vectors['negative']:
        data = h(case['input'])
        fmt = case['format']
        if fmt == 'dxid':
            run = lambda: dxid_verify(data, h(case['user']))
        elif fmt == 'plaintext':
            run = lambda: unpad_record(data)
        elif fmt == 'record':
            run = lambda: parse_dm_record(data)
        else:
            run = lambda: dxdm_parse(data)
        check(f"negative {case['name']}", refused(run))


def dxid_verify(data, user):
    if len(data) != 153 or data[:5] != b'DXID\x01' or data[5:21] != user:
        raise Refused('dxid framing')
    if not ed_verify(data[25:57], t_d('identity') + data[:89], data[89:]):
        raise Refused('dxid signature')


def dxdm_parse(data):
    if len(data) <= 26 or data[:5] != b'DXDM\x01' or data[5] not in (0, 1):
        raise Refused('dxdm framing')
    if struct.unpack('>I', data[22:26])[0] != len(data) - 26:
        raise Refused('dxdm length')


def photo_envelope(root, att_id, variant, salt, nonce_prefix, image):
    body_len = padme(max(len(image) + 4, 4096))
    header = b'DXP1\x01' + att_id + bytes([variant]) + salt + nonce_prefix + u32(body_len)
    digest = sha256(t_e('photo-header'), header)
    read_key = hkdf(root, salt, t_e('photo') + digest)
    commit_key = hkdf(root, salt, t_e('photo-commit') + digest)
    commitment = hmac256(commit_key, t_e('photo-commit'), header)
    body = u32(len(image)) + image + b'\0' * (body_len - 4 - len(image))
    chunks = b''
    count = (body_len + 65535) // 65536
    for index in range(count):
        nonce = nonce_prefix + u32(index) + bytes([1 if index + 1 == count else 0])
        chunks += aes_gcm(read_key, nonce, t_e('photo') + header + u32(index), body[index * 65536:(index + 1) * 65536])
    envelope = header + b'\x01' + u32(32) + commitment + b'\x04' + u32(len(chunks)) + chunks
    return envelope, sha256(t_e('photo-id'), envelope)


def photos(vectors):
    section = vectors['photos_dm']
    root = h(section['root'])
    for index, item in enumerate(section['envelopes']):
        dxp1 = h(item['dxp1'])
        envelope, envelope_id = photo_envelope(root, dxp1[5:21], dxp1[21], dxp1[22:54], dxp1[54:61], h(item['image']))
        check(f'message photo envelope {index}', envelope == dxp1 and envelope_id == h(item['envelope_id']))
    for index, item in enumerate(section['padding']):
        dxp1 = h(item['dxp1'])
        body_len = struct.unpack('>I', dxp1[61:65])[0]
        digest = sha256(t_e('photo-header'), dxp1[:65])
        commitment = hmac256(hkdf(root, dxp1[22:54], t_e('photo-commit') + digest), t_e('photo-commit'), dxp1[:65])
        well_formed = dxp1[:5] == b'DXP1\x01' and padme(body_len) == body_len and len(dxp1) == 107 + body_len + 16 * ((body_len + 65535) // 65536)
        check(f'message photo padding {index}', well_formed and commitment != dxp1[70:102] and sha256(t_e('photo-id'), dxp1) == h(item['envelope_id']))
    root_, entries = read_photo_set(Reader(h(section['photo_set'])), 4)
    check('message photo set', root_ == root and encode_photo_set(root_, entries) == h(section['photo_set']))
    ids = {h(item['envelope_id']) for item in section['envelopes']}
    check('message photo set pins every envelope', {variant[4] for entry in entries for variant in entry[4]} == ids)
    record = b'\x02' + synth_id('photo message') + synth_id('alice user') + synth_id('bob user') + u64(1793400100000)
    record += encode_body('pictures from the trip', (root, entries))
    check('message photo record', record == h(section['record']))
    fk = h(section['fk'])
    check('message photo commitment', hmac256(fk, t_d('frank'), record) == h(section['c_f']) and pad_record(fk, record) == h(section['plaintext']))
    check('message photo slots', section['slots'] == 4 and len(section['padding']) == 2)


def members_list(members):
    return u16(len(members)) + b''.join(members)


def read_members(data):
    count = struct.unpack('>H', data[:2])[0]
    if len(data) != 2 + 16 * count or not 1 <= count <= 100:
        raise Refused('member list')
    members = [data[2 + 16 * i:18 + 16 * i] for i in range(count)]
    if members != sorted(set(members)) or any(not any(member) for member in members):
        raise Refused('member order')
    return members


def members_digest(group, epoch, members):
    return sha256(t_g('members'), group, u32(epoch), members_list(members))


def epoch_body(group, family, epoch, kid, log_seq, digest, rotator, minute):
    return b'DXGE\x01' + group + bytes([family]) + u32(epoch) + kid + u64(log_seq) + digest + rotator + u32(minute)


def verify_epoch(record, group, members, log, head_seq, previous):
    if len(record) != 166 or record[:5] != b'DXGE\x01':
        raise Refused('epoch framing')
    record_group, family = record[5:21], record[21]
    epoch, kid = struct.unpack('>I', record[22:26])[0], record[26:42]
    log_seq, digest, rotator, minute = struct.unpack('>Q', record[42:50])[0], record[50:82], record[82:98], struct.unpack('>I', record[98:102])[0]
    if family not in (1, 2) or epoch == 0 or (family == 1) != any(kid) or not any(digest) or not any(rotator):
        raise Refused('epoch shape')
    if record_group != group or ('group' if family == 1 else 'crew') != log.kind or (family == 1 and log.id != group):
        raise Refused('epoch binding')
    at, _ = log.snapshot(log_seq)
    if log_seq > head_seq or log.next_seq <= log_seq or (log.deleted_at is not None and log.deleted_at <= log_seq):
        raise Refused('epoch position')
    if previous is None and epoch != 1 or previous is not None and (epoch != previous[0] + 1 or minute < previous[1]):
        raise Refused('epoch order')
    if rotator not in at or rotator not in members or any(member not in at for member in members):
        raise Refused('epoch members')
    if epoch == 1 and family == 1 and at[rotator][0] != 3:
        raise Refused('epoch founder')
    if members_digest(group, epoch, read_members(members_list(members))) != digest:
        raise Refused('epoch digest')
    if not ed_verify(at[rotator][1], t_g('epoch') + record[:102], record[102:]):
        raise Refused('epoch signature')
    return epoch, minute, kid, members


def group_scenario(vectors):
    section = vectors['group_log']
    group = h(section['group'])
    epochs = vectors['group_epochs']['epochs']
    seeds = {h(person['user']): h(person['plaintext'])[:32] for person in section['people']}
    log = Log('group', group)
    verified, previous = [], None
    for seq, item in enumerate(section['log']):
        entry = h(item['entry'])
        check(f'group entry {seq} signature', entry[167:] == ed_sign(seeds[entry[65:81]], t_g('log') + entry[:167]))
        log.apply(entry)
        check(f'group entry {seq} hash', log.head == h(item['hash']))
        for epoch in epochs:
            if epoch['log_seq'] != seq:
                continue
            members = read_members(h(epoch['members']))
            number, gsk = epoch['epoch'], h(epoch['gsk'])
            kid = hkdf(gsk, group, t_g('kid') + u32(number), 16)
            state_key = hkdf(gsk, group, t_g('state') + u32(number))
            digest = members_digest(group, number, members)
            rotator = synth_id(f"{epoch['rotator']} user")
            body = epoch_body(group, 1, number, kid, seq, digest, rotator, epoch['minute'])
            record = body + ed_sign(seeds[rotator], t_g('epoch') + body)
            check(f'group epoch {number}', record == h(epoch['record']) and kid == h(epoch['kid']) and state_key == h(epoch['state_key']) and digest == h(epoch['members_digest']))
            check(f'group epoch {number} kid info', t_g('kid') + u32(number) == h(epoch['kid_info']))
            verified.append(verify_epoch(record, group, members, log, log.next_seq - 1, previous))
            previous = (number, epoch['minute'])
        if seq == section['checkpoint_seq']:
            last = verified[-1]
            dxgc = b'DXGC\x01\x01' + group + log.body() + u32(last[0]) + u32(last[1]) + members_digest(group, last[0], last[3])
            check('group checkpoint', dxgc == h(section['checkpoint']))
    check('group log deleted', log.deleted_at == len(section['log']) - 1)
    crew = section['crew_succession']
    crew_log = Log('crew', h(crew['crew']))
    for seq, item in enumerate(crew['log']):
        if seq == len(crew['log']) - 1:
            check('crew successor', crew_log.successor() == synth_id('mo user'))
        crew_log.apply(h(item['entry']))
        check(f'crew succession entry {seq}', crew_log.head == h(item['hash']))
    chat, chat_epoch = h(crew['chat']), crew['chat_epoch']
    members = read_members(h(chat_epoch['members']))
    lia = synth_id('lia user')
    body = epoch_body(chat, 2, 1, b'\0' * 16, chat_epoch['log_seq'], members_digest(chat, 1, members), lia, 29_900_200)
    check('crew chat epoch', body + ed_sign(synth('lia aik seed'), t_g('epoch') + body) == h(chat_epoch['record']))
    verify_epoch(h(chat_epoch['record']), chat, members, crew_log, crew_log.next_seq - 1, None)
    dxgc = b'DXGC\x01\x02' + chat + crew_log.body() + u32(1) + u32(29_900_200) + members_digest(chat, 1, members)
    check('crew chat checkpoint', dxgc == h(crew['checkpoint']))
    check('group epochs crew chat', vectors['group_epochs']['crew_chat'] == chat_epoch)
    return log, verified, seeds


def state_content(group, version, log_seq, editor, name, topic, avatar):
    out = b'\x01' + group + u32(version) + u64(log_seq) + editor
    for field in (name.encode(), topic.encode(), avatar):
        out += u16(len(field)) + field
    return out


def parse_state_content(content):
    reader = Reader(content)
    if reader.u8() != 1:
        raise Refused('content version')
    group, version, log_seq, editor = reader.take(16), reader.u32(), reader.u64(), reader.take(16)
    name = reader.take(reader.u16()).decode()
    topic = reader.take(reader.u16()).decode()
    avatar = reader.take(reader.u16())
    reader.done()
    if not text_ok(name, 1, 64, 256, line_breaks=False) or not text_ok(topic, 0, 300, 1200) or version == 0:
        raise Refused('content text')
    if avatar:
        _, entries = read_photo_set(Reader(avatar), 1)
        if entries[0][5] or [variant[0] for variant in entries[0][4]] != [0, 1]:
            raise Refused('avatar')
    return group, version, log_seq, editor, name, topic, avatar


def open_state(gsk, sealed, group, epoch):
    if len(sealed) != 2105 or sealed[:5] != b'DXGS\x01' or sealed[5:21] != group or struct.unpack('>I', sealed[21:25])[0] != epoch:
        raise Refused('state header')
    key = hkdf(gsk, group, t_g('state') + u32(epoch))
    plain = aes_gcm_open(key, sealed[29:41], sealed[:29], sealed[41:])
    length = struct.unpack('>H', plain[:2])[0]
    if length > 1763 or any(plain[2 + length + 64:]):
        raise Refused('state padding')
    content, signature = plain[2:2 + length], plain[2 + length:2 + length + 64]
    parsed = parse_state_content(content)
    if parsed[0] != group or parsed[1] != struct.unpack('>I', sealed[25:29])[0]:
        raise Refused('state binding')
    return parsed, content, signature, plain


def check_state(parsed, content, signature, log, highest):
    members, _ = log.snapshot(parsed[2])
    editor = members.get(parsed[3])
    if editor is None or editor[0] < 2 or parsed[2] > log.next_seq - 1 or parsed[1] < highest:
        raise Refused('state editor')
    if not ed_verify(editor[1], t_g('state') + content, signature):
        raise Refused('state signature')


def group_states(vectors, log, seeds):
    group = h(vectors['group_log']['group'])
    epochs = vectors['group_epochs']['epochs']
    for case in vectors['group_state']:
        epoch = case['epoch']
        gsk = h(epochs[epoch - 1]['gsk'])
        avatar = h(case['avatar']) if case['avatar'] else b''
        editor = h(case['editor'])
        log_seq = 3 if case['state_version'] == 1 else 4
        content = state_content(group, case['state_version'], log_seq, editor, case['name'], case['topic'], avatar)
        signature = ed_sign(seeds[editor], t_g('state') + content)
        plain = u16(len(content)) + content + signature
        plain += b'\0' * (2048 - len(plain))
        aad = b'DXGS\x01' + group + u32(epoch) + u32(case['state_version'])
        nonce = h(case['nonce'])
        sealed = aad + nonce + aes_gcm(hkdf(gsk, group, t_g('state') + u32(epoch)), nonce, aad, plain)
        name = f"group state {case['state_version']} epoch {epoch}"
        check(name, content == h(case['content']) and signature == h(case['content_sig']) and plain == h(case['plaintext']) and sealed == h(case['dxgs']))
        parsed, opened, opened_signature, _ = open_state(gsk, sealed, group, epoch)
        check_state(parsed, opened, opened_signature, log, 0)
        check(f'{name} verifies', aad == h(case['aad']))


def key_share(group, family, epoch, from_user, to_user, gsk, session_key):
    parts = (1 if gsk else 0) | (2 if session_key else 0)
    out = b'\x10' + group + bytes([family]) + u32(epoch) + from_user + to_user + bytes([parts])
    if gsk:
        out += gsk + hkdf(gsk, group, t_g('kid') + u32(epoch), 16)
    return out + (session_key or b'')


def pad_control(record):
    total = 512 if record[0] == 0x10 else 2048
    return u32(len(record)) + record + b'\0' * (total - 4 - len(record))


def megolm_advance(ratchet, counter):
    parts = [ratchet[32 * i:32 * i + 32] for i in range(4)]
    counter += 1
    mask, top = 0x00FFFFFF, 3
    for index in range(4):
        if counter & mask == 0:
            top = index
            break
        mask >>= 8
    for index in range(3, top - 1, -1):
        parts[index] = hmac256(parts[top], bytes([index]))
    return b''.join(parts), counter


def megolm_encrypt(ratchet, index, seed, plaintext):
    expanded = hkdf(ratchet, b'\0', b'MEGOLM_KEYS', 80)
    ciphertext = cbc_encrypt(expanded[:32], expanded[64:], plaintext)
    body = b'\x03' + b'\x08' + varint(index) + b'\x12' + varint(len(ciphertext)) + ciphertext
    mac = hmac256(expanded[32:64], body)[:8]
    return body + mac + ed_sign(seed, body + mac)


def megolm_open(ratchet, message, public):
    if message[0] != 3 or len(message) < 75 or not ed_verify(public, message[:-64], message[-64:]):
        raise Refused('megolm signature')
    body, mac = message[:-72], message[-72:-64]
    parsed = fields(body[1:])
    expanded = hkdf(ratchet, b'\0', b'MEGOLM_KEYS', 80)
    if hmac256(expanded[32:64], body)[:8] != mac:
        raise Refused('megolm mac')
    return parsed[1], cbc_decrypt(expanded[:32], expanded[64:], parsed[2])


def megolm(vectors):
    section = vectors['megolm']
    group, k_frank = h(section['group']), h(section['k_frank'])
    for session in section['sessions']:
        ratchet, seed = h(session['ratchet']), h(session['signing_seed'])
        public = ed_public(seed)
        key = b'\x02' + u32(0) + ratchet + public
        key += ed_sign(seed, key)
        check(f"megolm {session['label']} session key", key == h(session['session_key']) and public == h(session['session_id']))
        current, counter = ratchet, 0
        exports = None
        for message in session['messages']:
            while counter < message['index']:
                current, counter = megolm_advance(current, counter)
                if counter == 2:
                    exports = b'\x01' + u32(2) + current + public
            plaintext = h(message['plaintext'])
            megolm_bytes = megolm_encrypt(current, counter, seed, plaintext)
            check(f"megolm {session['label']} message {message['index']}", megolm_bytes == h(message['megolm']))
            dxgm = b'DXGM\x01' + group + b'\x01' + u32(session['epoch']) + h(session['sender_device']) + public + u32(len(megolm_bytes)) + megolm_bytes
            check(f"megolm {session['label']} dxgm {message['index']}", dxgm == h(message['dxgm']))
            index, opened = megolm_open(current, megolm_bytes, public)
            fk, record = unpad_record(opened)
            parsed = parse_group_record(record)
            c_f = hmac256(fk, t_g('frank'), record)
            check(f"megolm {session['label']} open {message['index']}", index == message['index'] and opened == plaintext and record == h(message['record']) and c_f == h(message['c_f']))
            check(f"megolm {session['label']} record {message['index']}", parsed[2] == h(session['sender_user']) and parsed[3] == group and parsed[4] == session['epoch'])
            tag = hmac256(
                k_frank, t_g('report-tag'), c_f, h(session['sender_user']), h(session['sender_device']), group,
                b'\x01', u32(session['epoch']), u64(message['seq']), u64(message['minute']),
            )
            check(f"megolm {session['label']} report tag {message['index']}", tag == h(message['rt']))
        check(f"megolm {session['label']} export at 2", exports == h(session['export_at_2']))


def group_control(vectors):
    section = vectors['group_control']
    group = h(vectors['group_log']['group'])
    epochs = vectors['group_epochs']['epochs']
    hal, ivy, gul = synth_id('hal user'), synth_id('ivy user'), synth_id('gul user')
    ivy_session = next(item for item in vectors['megolm']['sessions'] if item['label'] == 'ivy sender')
    gul_session = next(item for item in vectors['megolm']['sessions'] if item['label'] == 'gul sender')
    for case in section['records']:
        if case['kind'] == 'key_share':
            parts = case['parts']
            record = key_share(group, 1, 2, ivy, hal, h(epochs[1]['gsk']) if parts & 1 else None, h(ivy_session['session_key']) if parts & 2 else None)
            check(f'group key share parts {parts}', record == h(case['record']) and pad_control(record) == h(case['plaintext']))
        else:
            state = vectors['group_state'][0]
            content, signature = h(state['content']), h(state['content_sig'])
            record = b'\x13' + group + b'\x01' + gul + synth_id('nia user') + u16(len(content)) + content + signature
            check('group invitation', record == h(case['record']) and pad_control(record) == h(case['plaintext']))
    for case, session, sender in ((section['sender_shares'][0], gul_session, gul), (section['sender_shares'][1], ivy_session, ivy)):
        record = key_share(group, 1, session['epoch'], sender, hal, None, h(session['session_key']))
        check(f"group sender share {case['label']}", pad_control(record) == h(case['plaintext']))
    for case in section['framing']:
        olm_bytes = h(case['olm'])
        dxgk = b'DXGK\x01' + bytes([case['olm_type']]) + h(case['sender_device']) + h(case['group']) + u32(len(olm_bytes)) + olm_bytes
        check(f"group copy framing {case['olm_type']}", dxgk == h(case['dxgk']))


def labels_and_limits(vectors):
    for item in vectors['labels']['t_g']:
        check(f"label {item['name']}", t_g(item['name']) == h(item['label']))
    check('store names', vectors['labels']['stores'] == ['deferred', 'groups', 'group_sessions', 'group_outbound', 'group_pending', 'group_messages'])
    limits = vectors['limits']
    check('limits', (limits['dxgl'], limits['dxge'], limits['dxgs'], limits['dxgk_max'], limits['dxgm_max']) == (231, 166, 2105, 2602, 22094))


def group_negatives(vectors):
    group = h(vectors['group_log']['group'])
    entries = [h(item['entry']) for item in vectors['group_log']['log']]
    epochs = vectors['group_epochs']['epochs']
    sessions = vectors['megolm']['sessions']

    def history(epoch_limit, entry_limit):
        log = Log('group', group)
        verified, previous = [], None
        for seq, entry in enumerate(entries[:entry_limit]):
            log.apply(entry)
            for epoch in epochs[:epoch_limit]:
                if epoch['log_seq'] == seq:
                    members = read_members(h(epoch['members']))
                    verified.append(verify_epoch(h(epoch['record']), group, members, log, seq, previous))
                    previous = (epoch['epoch'], epoch['minute'])
        return log, verified, previous

    for case in vectors['group_negative']:
        data = h(case['input'])
        fmt = case['format']
        if fmt == 'dxgl':
            log = history(0, case['at'])[0]
            run = lambda: log.apply(data)
        elif fmt == 'dxcl':
            run = lambda: Log('crew', group).apply(data)
        elif fmt == 'dxge':
            index = case['epoch_index']
            log, _, previous = history(index, epochs[index]['log_seq'] + 1)
            members = read_members(h(case['members']))
            run = lambda: verify_epoch(data, group, members, log, log.next_seq - 1, previous)
        elif fmt == 'dxgs':
            epoch = case['epoch']
            gsk = h(epochs[min(epoch, 4) - 1]['gsk'])
            log = history(4, 8)[0]
            run = lambda: check_state(*open_state(gsk, data, group, epoch)[:3], log, case['highest'])
        elif fmt == 'dxgk':
            run = lambda: dxgk_parse(data)
        elif fmt == 'dxgm':
            run = lambda: dxgm_header(data)
        elif fmt == 'key_share':
            index = case['epoch_index']
            _, verified, _ = history(index + 1, epochs[index]['log_seq'] + 1)
            run = lambda: accept_share(data, group, h(case['me']), case['listed'], verified)
        else:
            session = sessions[case['session']]
            run = lambda: open_group_message(data, session, group, h(case['claim_user']), h(case['claim_device']), case['advance'], h(case['c_f']))
        if case['code'] == 'ok':
            run()
            check(f"group positive {case['name']}", True)
        else:
            check(f"group negative {case['name']}", refused(run))


def dxgk_parse(data):
    if len(data) <= 42 or len(data) > 2602 or data[:5] != b'DXGK\x01' or data[5] not in (0, 1):
        raise Refused('dxgk framing')
    if not any(data[6:22]) or not any(data[22:38]) or struct.unpack('>I', data[38:42])[0] != len(data) - 42:
        raise Refused('dxgk fields')


def dxgm_header(data):
    if len(data) < 78 + 75 or len(data) > 22094 or data[:5] != b'DXGM\x01' or data[21] not in (1, 2):
        raise Refused('dxgm framing')
    if struct.unpack('>I', data[22:26])[0] == 0 or struct.unpack('>I', data[74:78])[0] != len(data) - 78:
        raise Refused('dxgm fields')
    message = data[78:]
    if message[0] != 3 or not ed_verify(data[42:74], message[:-64], message[-64:]):
        raise Refused('dxgm signature')
    fields(message[1:-72])


def accept_share(plaintext, group, me, listed, verified):
    record = control_record(plaintext)
    reader = Reader(record)
    if reader.u8() != 0x10:
        raise Refused('share kind')
    share_group, family, epoch = reader.take(16), reader.u8(), reader.u32()
    from_user, to_user, parts = reader.take(16), reader.take(16), reader.u8()
    if parts & 1:
        reader.take(48)
    if parts & 2:
        reader.take(229)
    reader.done()
    current = max(item[0] for item in verified)
    target = next((item for item in verified if item[0] == epoch), None)
    if share_group != group or family != 1 or to_user != me or not listed or target is None or epoch != current or from_user not in target[3]:
        raise Refused('share context')


def open_group_message(data, session, group, claim_user, claim_device, advance, c_f):
    if data[:5] != b'DXGM\x01' or data[5:21] != group or data[21] != 1 or struct.unpack('>I', data[22:26])[0] != session['epoch']:
        raise Refused('dxgm session binding')
    if data[42:74] != h(session['session_id']) or struct.unpack('>I', data[74:78])[0] != len(data) - 78:
        raise Refused('dxgm session id')
    message = data[78:]
    index = fields(message[1:-72])[1]
    if index < advance or message[0] != 3:
        raise Refused('index below the first known index')
    ratchet, counter = h(session['ratchet']), 0
    while counter < index:
        ratchet, counter = megolm_advance(ratchet, counter)
    _, plaintext = megolm_open(ratchet, message, h(session['session_id']))
    fk, record = unpad_record(plaintext)
    parsed = parse_group_record(record)
    if parsed[3] != group or parsed[4] != session['epoch']:
        raise Refused('record binding')
    if (parsed[2], data[26:42]) != (claim_user, claim_device):
        raise Refused('claim')
    if hmac256(fk, t_g('frank'), record) != c_f:
        raise Refused('commitment')


def main(path):
    raw = Path(path).read_bytes()
    vectors = json.loads(raw)
    print(f'vectors {hashlib.sha256(raw).hexdigest()}')
    rfc9180()
    identities(vectors)
    rosters(vectors)
    prekeys(vectors)
    records(vectors)
    crews(vectors)
    olm(vectors)
    negatives(vectors)
    photos(vectors)
    log, _, seeds = group_scenario(vectors)
    group_states(vectors, log, seeds)
    group_control(vectors)
    megolm(vectors)
    labels_and_limits(vectors)
    group_negatives(vectors)
    print('pass')


if __name__ == '__main__':
    try:
        main(sys.argv[1])
    except (Mismatch, Refused) as error:
        print(f'FAIL {error}')
        sys.exit(1)
