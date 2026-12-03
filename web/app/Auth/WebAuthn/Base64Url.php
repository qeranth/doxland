<?php

declare(strict_types=1);

namespace App\Auth\WebAuthn;

final class Base64Url
{
    public static function encode(string $bytes): string
    {
        return rtrim(strtr(base64_encode($bytes), '+/', '-_'), '=');
    }

    public static function decode(mixed $text, int $maxBytes): string
    {
        if (! is_string($text) || $text === '' || mb_strlen($text, '8bit') > intdiv($maxBytes * 4 + 2, 3) || preg_match('/\A[A-Za-z0-9_-]+\z/', $text) !== 1) {
            throw new PasskeyFailure('base64url');
        }
        $bytes = base64_decode(strtr($text, '-_', '+/'), true);
        if (! is_string($bytes) || mb_strlen($bytes, '8bit') > $maxBytes || self::encode($bytes) !== $text) {
            throw new PasskeyFailure('base64url');
        }

        return $bytes;
    }
}
