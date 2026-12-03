<?php

declare(strict_types=1);

namespace App\Auth;

final class WebCursor
{
    public const PATTERN = '[A-Za-z0-9_-]{16,200}';

    public static function encode(string $purpose, int $micros, string $id): string
    {
        $payload = $micros.'|'.$id;

        return self::base64url($payload.self::tag($purpose, $payload));
    }

    /** @return array{0: int, 1: string}|null */
    public static function decode(string $purpose, string $cursor): ?array
    {
        if (preg_match('/\A'.self::PATTERN.'\z/', $cursor) !== 1) {
            return null;
        }
        $raw = base64_decode(strtr($cursor, '-_', '+/'), true);
        if ($raw === false || mb_strlen($raw, '8bit') <= 16) {
            return null;
        }
        $payload = mb_substr($raw, 0, -16, '8bit');
        $tag = mb_substr($raw, -16, null, '8bit');
        if (! hash_equals(self::tag($purpose, $payload), $tag)) {
            return null;
        }
        if (preg_match('/\A(0|[1-9][0-9]{0,18})\|([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})\z/', $payload, $match) !== 1) {
            return null;
        }

        return [(int) $match[1], $match[2]];
    }

    private static function tag(string $purpose, string $payload): string
    {
        return mb_substr(hash_hmac('sha256', $purpose.'|'.$payload, Keys::derive('doxland-web-cursor-v1'), true), 0, 16, '8bit');
    }

    private static function base64url(string $bytes): string
    {
        return rtrim(strtr(base64_encode($bytes), '+/', '-_'), '=');
    }
}
