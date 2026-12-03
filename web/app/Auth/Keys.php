<?php

declare(strict_types=1);

namespace App\Auth;

use RuntimeException;

final class Keys
{
    public static function appKey(): string
    {
        $configured = config('app.key');
        if (! is_string($configured) || $configured === '') {
            throw new RuntimeException('APP_KEY is not configured.');
        }
        $raw = str_starts_with($configured, 'base64:')
            ? base64_decode(mb_substr($configured, 7), true)
            : $configured;
        if (! is_string($raw) || mb_strlen($raw, '8bit') !== 32) {
            throw new RuntimeException('APP_KEY is malformed.');
        }

        return $raw;
    }

    public static function derive(string $info): string
    {
        return hash_hkdf('sha256', self::appKey(), 32, $info);
    }
}
