<?php

declare(strict_types=1);

namespace App\Core;

use App\Support\Onion;
use InvalidArgumentException;

final class IpAddress
{
    private const MAPPED_PREFIX = "\0\0\0\0\0\0\0\0\0\0\xff\xff";

    public static function canonical(string $ip): string
    {
        $packed = self::pack($ip);
        if (mb_strlen($packed, '8bit') === 4) {
            return self::formatV4($packed);
        }
        if (str_starts_with($packed, self::MAPPED_PREFIX)) {
            return self::formatV4(mb_substr($packed, 12, null, '8bit'));
        }

        return self::formatV6($packed);
    }

    public static function subject(string $ip): string
    {
        $packed = self::pack($ip);
        if (mb_strlen($packed, '8bit') === 4) {
            return self::formatV4($packed);
        }
        if (str_starts_with($packed, self::MAPPED_PREFIX)) {
            return self::formatV4(mb_substr($packed, 12, null, '8bit'));
        }
        if (Onion::isCircuit($ip)) {
            return self::formatV6($packed);
        }

        return self::formatV6(mb_substr($packed, 0, 8, '8bit').str_repeat("\0", 8));
    }

    public static function isValid(string $ip): bool
    {
        try {
            self::pack($ip);

            return true;
        } catch (InvalidArgumentException) {
            return false;
        }
    }

    private static function pack(string $ip): string
    {
        if ($ip === '' || mb_strlen($ip, '8bit') > 45 || preg_match('/\A[0-9A-Fa-f:.]+\z/', $ip) !== 1) {
            throw new InvalidArgumentException('Invalid IP address.');
        }
        if (filter_var($ip, FILTER_VALIDATE_IP) === false) {
            throw new InvalidArgumentException('Invalid IP address.');
        }
        $packed = inet_pton($ip);
        if (! is_string($packed) || (mb_strlen($packed, '8bit') !== 4 && mb_strlen($packed, '8bit') !== 16)) {
            throw new InvalidArgumentException('Invalid IP address.');
        }

        return $packed;
    }

    private static function formatV4(string $packed): string
    {
        return implode('.', array_map(ord(...), mb_str_split($packed, 1, '8bit')));
    }

    private static function formatV6(string $packed): string
    {
        $groups = [];
        for ($i = 0; $i < 16; $i += 2) {
            $groups[] = (ord($packed[$i]) << 8) | ord($packed[$i + 1]);
        }

        $bestStart = -1;
        $bestLength = 0;
        $runStart = -1;
        foreach ($groups as $index => $group) {
            if ($group === 0) {
                if ($runStart < 0) {
                    $runStart = $index;
                }
                $length = $index - $runStart + 1;
                if ($length > $bestLength) {
                    $bestLength = $length;
                    $bestStart = $runStart;
                }
            } else {
                $runStart = -1;
            }
        }

        $hex = array_map(static fn (int $group): string => dechex($group), $groups);
        if ($bestLength < 2) {
            return implode(':', $hex);
        }

        $head = implode(':', array_slice($hex, 0, $bestStart));
        $tail = implode(':', array_slice($hex, $bestStart + $bestLength));

        return $head.'::'.$tail;
    }
}
