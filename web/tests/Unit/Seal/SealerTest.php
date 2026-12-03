<?php

declare(strict_types=1);

namespace Tests\Unit\Seal;

use App\Seal\Layout;
use App\Seal\Purpose;
use App\Seal\Sealer;
use App\Seal\SealFailure;
use PHPUnit\Framework\TestCase;

final class SealerTest extends TestCase
{
    private const KEY_HEX = '101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f';

    public function test_padme_matches_the_e2e_definition(): void
    {
        $cases = [2 => 2, 3 => 3, 4 => 4, 9 => 10, 64 => 64, 65 => 72, 68 => 72, 69 => 72, 73 => 80, 100 => 104, 255 => 256, 1000 => 1024, 4096 => 4096, 4097 => 4352, 65536 => 65536, 65537 => 67584];
        foreach ($cases as $length => $expected) {
            $this->assertSame($expected, Sealer::padme($length), (string) $length);
        }
        for ($length = 2; $length < 5000; $length++) {
            $padded = Sealer::padme($length);
            $this->assertGreaterThanOrEqual($length, $padded);
            $this->assertSame($padded, Sealer::padme($padded));
        }
    }

    public function test_every_purpose_round_trips_and_pads_as_registered(): void
    {
        foreach (Purpose::cases() as $purpose) {
            foreach (['', 'a', str_repeat('x', 60), str_repeat('y', 61), 'çok güzel · 漢字 · العربية'] as $text) {
                $data = $purpose === Purpose::VaultWrap ? random_bytes(65) : mb_strcut($text, 0, $purpose->maxBytes(), 'UTF-8');
                $sealed = Sealer::seal($purpose, self::key(), 'row-1', 3, $data);
                $this->assertSame($purpose->sealedLength(mb_strlen($data, '8bit')), mb_strlen($sealed, '8bit'));
                $this->assertSame($data, Sealer::open($purpose, self::key(), 'row-1', 3, $sealed));
                $this->assertStringStartsWith("DXS1\x01".pack('n', $purpose->value), $sealed);
            }
        }
        $this->assertSame(31 + 64 + 16, mb_strlen(Sealer::seal(Purpose::BanReason, self::key(), 'u', 0, 'spam'), '8bit'));
        $this->assertSame(31 + 4 + 32 + 16, mb_strlen(Sealer::seal(Purpose::TotpSecret, self::key(), 'u', 0, str_repeat('A', 32)), '8bit'));
    }

    public function test_the_format_is_reproduced_by_an_independent_construction(): void
    {
        $sealed = Sealer::seal(Purpose::PasskeyName, self::key(), '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b', 7, 'my phone');
        $header = mb_substr($sealed, 0, 31, '8bit');
        $nonce = mb_substr($sealed, 7, 24, '8bit');
        $table = 'web.user_passkeys';
        $column = 'name';
        $row = '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b';
        $aad = $header.chr(mb_strlen($table, '8bit')).$table.chr(mb_strlen($column, '8bit')).$column.chr(mb_strlen($row, '8bit')).$row.pack('N', 7);
        $subkey = hash_hkdf('sha256', self::key(), 32, "doxland-seal-v1 passkey_name\0", 'doxland-seal-v1');
        $record = sodium_crypto_aead_xchacha20poly1305_ietf_decrypt(mb_substr($sealed, 31, null, '8bit'), $aad, $nonce, $subkey);
        $this->assertIsString($record);
        $this->assertSame(64, mb_strlen($record, '8bit'));
        $this->assertSame(pack('N', 8).'my phone'.str_repeat("\0", 52), $record);
    }

    public function test_any_change_of_record_or_binding_fails(): void
    {
        $sealed = Sealer::seal(Purpose::BanReason, self::key(), 'u-1', 2, 'repeated spam');
        $attempts = [
            'row' => fn (): string => Sealer::open(Purpose::BanReason, self::key(), 'u-2', 2, $sealed),
            'version' => fn (): string => Sealer::open(Purpose::BanReason, self::key(), 'u-1', 3, $sealed),
            'purpose' => fn (): string => Sealer::open(Purpose::SessionSummary, self::key(), 'u-1', 2, $sealed),
            'key' => fn (): string => Sealer::open(Purpose::BanReason, str_repeat("\x42", 32), 'u-1', 2, $sealed),
            'truncated' => fn (): string => Sealer::open(Purpose::BanReason, self::key(), 'u-1', 2, mb_substr($sealed, 0, -1, '8bit')),
            'extended' => fn (): string => Sealer::open(Purpose::BanReason, self::key(), 'u-1', 2, $sealed."\0"),
            'magic' => fn (): string => Sealer::open(Purpose::BanReason, self::key(), 'u-1', 2, 'DXS2'.mb_substr($sealed, 4, null, '8bit')),
            'version byte' => fn (): string => Sealer::open(Purpose::BanReason, self::key(), 'u-1', 2, "DXS1\x02".mb_substr($sealed, 5, null, '8bit')),
            'zero nonce' => fn (): string => Sealer::open(Purpose::BanReason, self::key(), 'u-1', 2, mb_substr($sealed, 0, 7, '8bit').str_repeat("\0", 24).mb_substr($sealed, 31, null, '8bit')),
        ];
        foreach ([7, 20, 31, 40, mb_strlen($sealed, '8bit') - 1] as $offset) {
            $flipped = $sealed;
            $flipped[$offset] = chr(ord($flipped[$offset]) ^ 0x01);
            $attempts['bit '.$offset] = fn (): string => Sealer::open(Purpose::BanReason, self::key(), 'u-1', 2, $flipped);
        }
        foreach ($attempts as $name => $attempt) {
            try {
                $attempt();
                $this->fail('opened after a change of '.$name);
            } catch (SealFailure $failure) {
                $this->assertSame('auth_failed', $failure->reason, $name);
            }
        }
    }

    public function test_authenticated_records_with_bad_padding_or_text_fail(): void
    {
        $cases = [
            'padding' => pack('N', 3).'abc'.str_repeat("\0", 56).'x',
            'length' => pack('N', 61).str_repeat('a', 60),
            'utf8' => pack('N', 2)."\xC3\x28".str_repeat("\0", 58),
            'size' => pack('N', 3).'abc'.str_repeat("\0", 61),
        ];
        foreach ($cases as $name => $record) {
            $sealed = self::rawSeal(Purpose::BanReason, 'u-1', 0, $record);
            try {
                Sealer::open(Purpose::BanReason, self::key(), 'u-1', 0, $sealed);
                $this->fail('accepted a record with bad '.$name);
            } catch (SealFailure $failure) {
                $this->assertSame('auth_failed', $failure->reason, $name);
            }
        }
    }

    public function test_seals_are_randomised_and_refuse_bad_input(): void
    {
        $this->assertNotSame(
            Sealer::seal(Purpose::BanReason, self::key(), 'u-1', 0, 'same'),
            Sealer::seal(Purpose::BanReason, self::key(), 'u-1', 0, 'same'),
        );
        $refusals = [
            'too long' => fn (): string => Sealer::seal(Purpose::PasskeyName, self::key(), 'u', 0, str_repeat('a', 257)),
            'invalid text' => fn (): string => Sealer::seal(Purpose::PasskeyName, self::key(), 'u', 0, "\xFF"),
            'zero key' => fn (): string => Sealer::seal(Purpose::PasskeyName, str_repeat("\0", 32), 'u', 0, 'a'),
            'short key' => fn (): string => Sealer::seal(Purpose::PasskeyName, 'short', 'u', 0, 'a'),
            'empty row' => fn (): string => Sealer::seal(Purpose::PasskeyName, self::key(), '', 0, 'a'),
            'long row' => fn (): string => Sealer::seal(Purpose::PasskeyName, self::key(), str_repeat('r', 256), 0, 'a'),
            'negative version' => fn (): string => Sealer::seal(Purpose::PasskeyName, self::key(), 'u', -1, 'a'),
        ];
        foreach ($refusals as $name => $attempt) {
            try {
                $attempt();
                $this->fail('sealed with '.$name);
            } catch (SealFailure $failure) {
                $this->assertSame('refused', $failure->reason, $name);
            }
        }
    }

    private static function key(): string
    {
        return (string) hex2bin(self::KEY_HEX);
    }

    private static function rawSeal(Purpose $purpose, string $row, int $version, string $record): string
    {
        $nonce = random_bytes(24);
        $header = 'DXS1'."\x01".pack('n', $purpose->value).$nonce;

        return $header.sodium_crypto_aead_xchacha20poly1305_ietf_encrypt($record, Sealer::aad($header, Layout::of($purpose), $row, $version), $nonce, Sealer::purposeKey(Layout::of($purpose), self::key()));
    }
}
