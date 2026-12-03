<?php

declare(strict_types=1);

namespace Tests\Support;

use InvalidArgumentException;

final class Cbor
{
    public static function encode(mixed $value): string
    {
        return match (true) {
            $value instanceof Bytes => self::head(2, mb_strlen($value->bytes, '8bit')).$value->bytes,
            $value instanceof RawCbor => $value->bytes,
            is_int($value) && $value >= 0 => self::head(0, $value),
            is_int($value) => self::head(1, -1 - $value),
            is_string($value) => self::head(3, mb_strlen($value, '8bit')).$value,
            $value === false => "\xF4",
            $value === true => "\xF5",
            $value === null => "\xF6",
            is_array($value) && array_is_list($value) => self::head(4, count($value)).implode('', array_map(self::encode(...), $value)),
            default => throw new InvalidArgumentException('unsupported value'),
        };
    }

    /** @param list<array{0: int|string, 1: mixed}> $entries */
    public static function map(array $entries): string
    {
        $out = self::head(5, count($entries));
        foreach ($entries as [$key, $value]) {
            $out .= self::encode($key).self::encode($value);
        }

        return $out;
    }

    public static function raw(string $bytes): RawCbor
    {
        return new RawCbor($bytes);
    }

    public static function head(int $major, int $argument): string
    {
        $type = $major << 5;

        return match (true) {
            $argument < 24 => chr($type | $argument),
            $argument < 0x100 => chr($type | 24).chr($argument),
            $argument < 0x10000 => chr($type | 25).pack('n', $argument),
            $argument < 0x100000000 => chr($type | 26).pack('N', $argument),
            default => chr($type | 27).pack('J', $argument),
        };
    }
}
