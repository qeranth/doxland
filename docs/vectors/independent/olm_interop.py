import base64
import json
import struct
import subprocess
import sys
import tempfile
from pathlib import Path

import olm

GROUP = b'interop-group-id'
SENDER = b'interop-sender-u'
EPOCH = 0x31313131


def b64decode(text):
    return base64.b64decode(text + '=' * (-len(text) % 4))


def b64encode(data):
    return base64.b64encode(data).decode().rstrip('=')


def padded(kind, ids, text):
    record = bytes([kind]) + b''.join(ids)
    if kind == 0x21:
        record += struct.pack('>I', EPOCH)
    record += b'20261109' + struct.pack('>H', len(text)) + text.encode()
    inner = 32 + len(record)
    out = struct.pack('>I', inner) + b'K' * 32 + record
    return out + b'\0' * (256 - len(out))


def check(name, ok):
    if not ok:
        print(f'FAIL {name}')
        sys.exit(1)
    print(f'ok {name}')


class Harness:
    def __init__(self, binary, directory):
        self.binary = binary
        self.directory = Path(directory)

    def run(self, step):
        subprocess.run([self.binary, step, str(self.directory)], check=True, timeout=120)

    def write(self, name, value):
        (self.directory / name).write_text(json.dumps(value))

    def read(self, name):
        return json.loads((self.directory / name).read_text())


def message(kind, body):
    return olm.OlmPreKeyMessage(body) if kind == 0 else olm.OlmMessage(body)


def rust_starts_olm(harness):
    bob = olm.Account()
    bob.generate_one_time_keys(1)
    one_time = next(iter(bob.one_time_keys['curve25519'].values()))
    bob.mark_keys_as_published()
    harness.write('libolm-bob.json', {'ik': b64decode(bob.identity_keys['curve25519']).hex(), 'otk': b64decode(one_time).hex()})
    harness.run('olm-start')
    alice = harness.read('rust-alice.json')
    check('vodozemac starts with a pre-key message', alice['type'] == 0)
    first = message(0, b64encode(bytes.fromhex(alice['olm'])))
    session = olm.InboundSession(bob, first, b64encode(bytes.fromhex(alice['ik'])))
    bob.remove_one_time_keys(session)
    check('libolm opens the vodozemac session start', session.decrypt(first).encode() == bytes.fromhex(alice['plaintext']))
    reply_plain = padded(0x01, [b'interop-messag-3', b'interop-bob-user', b'interop-alice-us'], 'libolm replies')
    reply = session.encrypt(reply_plain)
    harness.write('libolm-reply.json', {'type': reply.message_type, 'olm': b64decode(reply.ciphertext).hex(), 'plaintext': reply_plain.hex()})
    harness.run('olm-finish')
    check('vodozemac opens the libolm reply', harness.read('rust-olm-finish.json')['ok'] is True)


def libolm_starts_olm(harness):
    harness.run('olm-keys')
    bob = harness.read('rust-bob.json')
    alice = olm.Account()
    session = olm.OutboundSession(alice, b64encode(bytes.fromhex(bob['ik'])), b64encode(bytes.fromhex(bob['otk'])))
    plain = padded(0x01, [b'interop-messag-4', b'interop-alice-us', b'interop-bob-user'], 'libolm starts the session')
    start = session.encrypt(plain)
    harness.write('libolm-alice.json', {
        'ik': b64decode(alice.identity_keys['curve25519']).hex(),
        'type': start.message_type,
        'olm': b64decode(start.ciphertext).hex(),
        'plaintext': plain.hex(),
    })
    harness.run('olm-answer')
    answer = harness.read('rust-answer.json')
    opened = session.decrypt(message(answer['type'], b64encode(bytes.fromhex(answer['olm']))))
    check('libolm opens the vodozemac answer', opened.encode() == bytes.fromhex(answer['plaintext']))


def rust_sends_megolm(harness):
    harness.run('megolm-send')
    sent = harness.read('rust-megolm.json')
    inbound = olm.InboundGroupSession(b64encode(bytes.fromhex(sent['session_key'])))
    for index, item in enumerate(sent['messages']):
        plaintext, position = inbound.decrypt(b64encode(bytes.fromhex(item['megolm'])))
        check(f'libolm opens vodozemac megolm message {index}', plaintext.encode() == bytes.fromhex(item['plaintext']) and position == index)


def libolm_sends_megolm(harness):
    outbound = olm.OutboundGroupSession()
    session_key = b64decode(outbound.session_key).hex()
    messages = []
    for index, text in enumerate(['libolm group one', 'libolm group two', 'libolm group three']):
        plain = padded(0x21, [b'interop-lmessag' + bytes([0x30 + index]), SENDER, GROUP], text)
        messages.append({'megolm': b64decode(outbound.encrypt(plain)).hex(), 'plaintext': plain.hex()})
    harness.write('libolm-megolm.json', {'session_key': session_key, 'messages': messages})
    harness.run('megolm-receive')
    check('vodozemac opens every libolm megolm message', harness.read('rust-megolm-receive.json')['messages'] == 3)


def main(binary, scratch):
    with tempfile.TemporaryDirectory(dir=scratch) as directory:
        harness = Harness(binary, directory)
        rust_starts_olm(harness)
        libolm_starts_olm(harness)
        rust_sends_megolm(harness)
        libolm_sends_megolm(harness)
    print('pass')


if __name__ == '__main__':
    main(sys.argv[1], sys.argv[2])
