<?php

declare(strict_types=1);

namespace App\Auth;

final class RecoveryCodes
{
    public const COUNT = 10;

    private const ALPHABET = 'abcdefghijklmnopqrstuvwxyz234567';

    /** @return list<string> */
    public static function generate(): array
    {
        $codes = [];
        while (count($codes) < self::COUNT) {
            $raw = '';
            for ($i = 0; $i < 12; $i++) {
                $raw .= self::ALPHABET[random_int(0, 31)];
            }
            $codes[$raw] = mb_substr($raw, 0, 4).'-'.mb_substr($raw, 4, 4).'-'.mb_substr($raw, 8, 4);
        }

        return array_values($codes);
    }

    public static function normalise(string $input): ?string
    {
        $normalised = strtr(str_replace(['-', ' '], '', $input), 'ABCDEFGHIJKLMNOPQRSTUVWXYZ', 'abcdefghijklmnopqrstuvwxyz');

        return preg_match('/\A[a-z2-7]{12}\z/', $normalised) === 1 ? $normalised : null;
    }

    public static function hashHex(string $normalised): string
    {
        return hash_hmac('sha256', $normalised, Keys::derive('doxland-recovery-v1'));
    }
}
