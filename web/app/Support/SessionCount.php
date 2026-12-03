<?php

declare(strict_types=1);

namespace App\Support;

use Carbon\CarbonImmutable;
use Illuminate\Contracts\Session\Session;
use InvalidArgumentException;

final class SessionCount
{
    public const KEY = '/\Adoxland\.[a-z_]{1,32}\z/';

    public static function read(Session $session, string $key, string $user, int $ttl, int $max): int|null|false
    {
        $cached = $session->get(self::key($key));
        $now = CarbonImmutable::now()->getTimestamp();
        if (! is_array($cached) || ($cached['user'] ?? null) !== $user || ! is_int($cached['at'] ?? null)
            || $cached['at'] > $now || $now - $cached['at'] >= $ttl || ! array_key_exists('count', $cached)) {
            return false;
        }
        $count = $cached['count'];

        return $count === null || (is_int($count) && $count >= 0 && $count <= $max) ? $count : false;
    }

    public static function put(Session $session, string $key, string $user, ?int $count, int $max): void
    {
        if ($count !== null && ($count < 0 || $count > $max)) {
            throw new InvalidArgumentException('A remembered count is 0 to its bound.');
        }
        $session->put(self::key($key), ['user' => $user, 'at' => CarbonImmutable::now()->getTimestamp(), 'count' => $count]);
    }

    private static function key(string $key): string
    {
        return preg_match(self::KEY, $key) === 1 ? $key : throw new InvalidArgumentException('Unknown session count.');
    }
}
