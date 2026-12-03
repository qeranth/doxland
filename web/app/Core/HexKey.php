<?php

declare(strict_types=1);

namespace App\Core;

final class HexKey
{
    public static function decode(#[\SensitiveParameter] mixed $value, string $variable): string
    {
        if (! is_string($value) || preg_match('/\A[0-9a-f]{64}\z/', $value) !== 1) {
            throw new MisconfiguredService($variable);
        }
        $raw = hex2bin($value);
        if (! is_string($raw) || mb_strlen($raw, '8bit') !== 32) {
            throw new MisconfiguredService($variable);
        }

        return $raw;
    }
}
