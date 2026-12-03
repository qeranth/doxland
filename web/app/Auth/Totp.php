<?php

declare(strict_types=1);

namespace App\Auth;

final class Totp
{
    public const PERIOD = 30;

    public const DIGITS = 6;

    public const WINDOW = 1;

    public const SECRET_BYTES = 20;

    public static function generateSecret(): string
    {
        return Base32::encode(random_bytes(self::SECRET_BYTES));
    }

    public static function step(int $timestamp): int
    {
        return intdiv($timestamp, self::PERIOD);
    }

    public static function code(string $key, int $step, int $digits = self::DIGITS, string $algorithm = 'sha1'): string
    {
        $mac = hash_hmac($algorithm, pack('J', $step), $key, true);
        $offset = ord($mac[mb_strlen($mac, '8bit') - 1]) & 0x0F;
        $binary = ((ord($mac[$offset]) & 0x7F) << 24)
            | (ord($mac[$offset + 1]) << 16)
            | (ord($mac[$offset + 2]) << 8)
            | ord($mac[$offset + 3]);

        return mb_str_pad((string) ($binary % (10 ** $digits)), $digits, '0', STR_PAD_LEFT);
    }

    public static function verify(string $secret, string $code, int $timestamp, ?int $lastUsedStep): ?int
    {
        if (preg_match('/\A[0-9]{6}\z/', $code) !== 1) {
            return null;
        }
        $key = Base32::decode($secret);
        if ($key === null) {
            return null;
        }
        $current = self::step($timestamp);
        $matched = null;
        for ($offset = -self::WINDOW; $offset <= self::WINDOW; $offset++) {
            $step = $current + $offset;
            if ($step < 0) {
                continue;
            }
            $valid = hash_equals(self::code($key, $step), $code);
            if ($valid && ($lastUsedStep === null || $step > $lastUsedStep)) {
                $matched = $step;
            }
        }

        return $matched;
    }

    public static function provisioningUri(string $issuer, string $username, string $secret): string
    {
        return 'otpauth://totp/'.rawurlencode($issuer).':'.rawurlencode($username)
            .'?secret='.$secret
            .'&issuer='.rawurlencode($issuer)
            .'&algorithm=SHA1&digits='.self::DIGITS.'&period='.self::PERIOD;
    }
}
