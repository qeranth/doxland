<?php

declare(strict_types=1);

namespace App\Keyd;

final class Protocol
{
    public const MAGIC = 'DXK1';

    public const MAX_FRAME = 32768;

    public const HEADER = 9;

    public const OP_HELLO = 0x01;

    public const OP_NEW_DEK = 0x02;

    public const OP_UNWRAP = 0x03;

    public const OP_REWRAP = 0x04;

    public const OP_PURPOSE_KEY = 0x05;

    public const OP_GEN_USAGE = 0x06;

    public const OK = 0;

    public const SEALED = 1;

    public const DENIED = 2;

    public const MALFORMED = 3;

    public const UNKNOWN_GENERATION = 4;

    public const RETIRED_GENERATION = 5;

    public const AUTH_FAILED = 6;

    public const LIMIT = 7;

    public const BUSY = 8;

    public const STATUS_REASONS = [
        self::SEALED => 'sealed',
        self::DENIED => 'denied',
        self::MALFORMED => 'malformed',
        self::LIMIT => 'limit',
        self::BUSY => 'busy',
    ];

    public static function frame(int $op, int $requestId, string $fields): string
    {
        $body = self::MAGIC.chr($op).pack('N', $requestId).$fields;
        $length = mb_strlen($body, '8bit');
        if ($length > self::MAX_FRAME) {
            throw KeydUnavailable::of('limit');
        }

        return pack('N', $length).$body;
    }

    public static function frameLength(string $prefix): int
    {
        if (mb_strlen($prefix, '8bit') !== 4) {
            throw KeydUnavailable::malformed();
        }
        $length = self::u32($prefix, 0);
        if ($length < self::HEADER || $length > self::MAX_FRAME) {
            throw KeydUnavailable::malformed();
        }

        return $length;
    }

    /** @return array{0: int, 1: string} */
    public static function response(string $body, int $requestId): array
    {
        if (mb_strlen($body, '8bit') < self::HEADER || ! str_starts_with($body, self::MAGIC) || self::u32($body, 5) !== $requestId) {
            throw KeydUnavailable::malformed();
        }
        $status = ord($body[4]);
        if ($status > self::BUSY) {
            throw KeydUnavailable::malformed();
        }

        return [$status, mb_substr($body, self::HEADER, null, '8bit')];
    }

    public static function ref(string $ref): string
    {
        if (preg_match(Domain::REF, $ref) !== 1) {
            throw KeydUnavailable::of('failed');
        }

        return chr(mb_strlen($ref, '8bit')).$ref;
    }

    public static function item(WrappedKey $key): string
    {
        return chr($key->domain).self::ref($key->ref).$key->wrapped;
    }

    public static function itemLength(WrappedKey $key): int
    {
        return 2 + mb_strlen($key->ref, '8bit') + WrappedKey::LENGTH;
    }

    public static function u32(string $bytes, int $offset): int
    {
        $unpacked = unpack('N', $bytes, $offset);
        if (! is_array($unpacked) || ! is_int($unpacked[1] ?? null)) {
            throw KeydUnavailable::malformed();
        }

        return $unpacked[1];
    }

    public static function u64(string $bytes, int $offset): int
    {
        $unpacked = unpack('J', $bytes, $offset);
        if (! is_array($unpacked) || ! is_int($unpacked[1] ?? null) || $unpacked[1] < 0) {
            throw KeydUnavailable::malformed();
        }

        return $unpacked[1];
    }

    public static function exactLength(string $fields, int $length): void
    {
        if (mb_strlen($fields, '8bit') !== $length) {
            throw KeydUnavailable::malformed();
        }
    }
}
