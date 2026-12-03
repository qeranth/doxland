<?php

declare(strict_types=1);

namespace Tests\Unit\Account;

use App\Auth\Base32;
use App\Auth\Totp;
use PHPUnit\Framework\Attributes\DataProvider;
use PHPUnit\Framework\TestCase;

final class TotpTest extends TestCase
{
    /** @return iterable<string, array{string, string, int, string}> */
    public static function rfc6238(): iterable
    {
        $sha1 = '12345678901234567890';
        $sha256 = '12345678901234567890123456789012';
        $sha512 = '1234567890123456789012345678901234567890123456789012345678901234';
        $vectors = [
            [59, '94287082', '46119246', '90693936'],
            [1111111109, '07081804', '68084774', '25091201'],
            [1111111111, '14050471', '67062674', '99943326'],
            [1234567890, '89005924', '91819424', '93441116'],
            [2000000000, '69279037', '90698825', '38618901'],
            [20000000000, '65353130', '77737706', '47863826'],
        ];
        foreach ($vectors as [$time, $one, $two, $five]) {
            yield 'sha1 '.$time => ['sha1', $sha1, $time, $one];
            yield 'sha256 '.$time => ['sha256', $sha256, $time, $two];
            yield 'sha512 '.$time => ['sha512', $sha512, $time, $five];
        }
    }

    #[DataProvider('rfc6238')]
    public function test_rfc_6238_vectors(string $algorithm, string $key, int $time, string $expected): void
    {
        $this->assertSame($expected, Totp::code($key, Totp::step($time), 8, $algorithm));
        $this->assertSame(mb_substr($expected, -6), Totp::code($key, Totp::step($time), 6, $algorithm));
    }

    public function test_verify_accepts_one_step_of_drift_and_returns_the_step(): void
    {
        $secret = Base32::encode('12345678901234567890');
        $time = 1111111111;
        $step = Totp::step($time);
        foreach ([-1, 0, 1] as $offset) {
            $code = Totp::code('12345678901234567890', $step + $offset);
            $this->assertSame($step + $offset, Totp::verify($secret, $code, $time, null));
        }
        $this->assertNull(Totp::verify($secret, Totp::code('12345678901234567890', $step + 2), $time, null));
        $this->assertNull(Totp::verify($secret, Totp::code('12345678901234567890', $step - 2), $time, null));
    }

    public function test_verify_rejects_replayed_and_older_steps(): void
    {
        $secret = Base32::encode('12345678901234567890');
        $time = 1234567890;
        $step = Totp::step($time);
        $code = Totp::code('12345678901234567890', $step);
        $this->assertNull(Totp::verify($secret, $code, $time, $step));
        $this->assertNull(Totp::verify($secret, $code, $time, $step + 1));
        $this->assertSame($step, Totp::verify($secret, $code, $time, $step - 1));
    }

    public function test_verify_rejects_malformed_codes_and_secrets(): void
    {
        $secret = Base32::encode('12345678901234567890');
        foreach (['', '12345', '1234567', 'abcdef', '12 345', "123456\n", '１２３４５６'] as $code) {
            $this->assertNull(Totp::verify($secret, $code, 1111111111, null));
        }
        $this->assertNull(Totp::verify('not base32!', '123456', 1111111111, null));
    }

    public function test_generated_secrets_are_160_bit_base32(): void
    {
        $a = Totp::generateSecret();
        $b = Totp::generateSecret();
        $this->assertMatchesRegularExpression('/\A[A-Z2-7]{32}\z/', $a);
        $this->assertSame(20, mb_strlen((string) Base32::decode($a), '8bit'));
        $this->assertNotSame($a, $b);
    }

    public function test_provisioning_uri(): void
    {
        $this->assertSame(
            'otpauth://totp/doxland:alice_01?secret=JBSWY3DPEHPK3PXP&issuer=doxland&algorithm=SHA1&digits=6&period=30',
            Totp::provisioningUri('doxland', 'alice_01', 'JBSWY3DPEHPK3PXP'),
        );
    }
}
