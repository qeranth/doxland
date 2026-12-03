<?php

declare(strict_types=1);

namespace App\Auth\WebAuthn;

final class Cbor
{
    public const MAX_INPUT = 16_384;

    public const MAX_DEPTH = 8;

    public const MAX_ITEMS = 64;

    public const MAX_STRING = 2048;

    private int $offset;

    private function __construct(
        private readonly string $data,
        private readonly int $length,
        int $offset,
    ) {
        $this->offset = $offset;
    }

    /** @return CborBytes|CborMap|string|int|bool|list<mixed>|null */
    public static function decode(string $data): CborBytes|CborMap|string|int|bool|array|null
    {
        [$value, $end] = self::decodePrefix($data, 0);
        if ($end !== mb_strlen($data, '8bit')) {
            throw new PasskeyFailure('cbor_trailing');
        }

        return $value;
    }

    /** @return array{0: CborBytes|CborMap|string|int|bool|list<mixed>|null, 1: int} */
    public static function decodePrefix(string $data, int $offset): array
    {
        $length = mb_strlen($data, '8bit');
        if ($length > self::MAX_INPUT || $offset < 0 || $offset >= $length) {
            throw new PasskeyFailure('cbor_size');
        }
        $parser = new self($data, $length, $offset);
        $value = $parser->item(1);

        return [$value, $parser->offset];
    }

    /** @return CborBytes|CborMap|string|int|bool|list<mixed>|null */
    private function item(int $depth): CborBytes|CborMap|string|int|bool|array|null
    {
        if ($depth > self::MAX_DEPTH) {
            throw new PasskeyFailure('cbor_depth');
        }
        $initial = $this->byte();
        $major = $initial >> 5;
        $info = $initial & 0x1F;
        if ($major === 7) {
            return match ($info) {
                20 => false,
                21 => true,
                22 => null,
                default => throw new PasskeyFailure('cbor_simple'),
            };
        }
        if ($major === 6) {
            throw new PasskeyFailure('cbor_tag');
        }
        $argument = $this->argument($info);

        return match ($major) {
            0 => $argument,
            1 => -1 - $argument,
            2 => new CborBytes($this->bytes($argument)),
            3 => $this->text($argument),
            4 => $this->list($argument, $depth),
            default => $this->map($argument, $depth),
        };
    }

    private function argument(int $info): int
    {
        if ($info < 24) {
            return $info;
        }
        $size = match ($info) {
            24 => 1,
            25 => 2,
            26 => 4,
            27 => 8,
            default => throw new PasskeyFailure('cbor_length'),
        };
        $raw = $this->take($size);
        if ($size === 8 && ord($raw[0]) >= 0x80) {
            throw new PasskeyFailure('cbor_integer');
        }
        $value = 0;
        for ($i = 0; $i < $size; $i++) {
            $value = ($value << 8) | ord($raw[$i]);
        }

        return $value;
    }

    private function bytes(int $length): string
    {
        if ($length > self::MAX_STRING) {
            throw new PasskeyFailure('cbor_string');
        }

        return $this->take($length);
    }

    private function text(int $length): string
    {
        $text = $this->bytes($length);
        if (! mb_check_encoding($text, 'UTF-8')) {
            throw new PasskeyFailure('cbor_utf8');
        }

        return $text;
    }

    /** @return list<mixed> */
    private function list(int $count, int $depth): array
    {
        if ($count > self::MAX_ITEMS) {
            throw new PasskeyFailure('cbor_items');
        }
        $items = [];
        for ($i = 0; $i < $count; $i++) {
            $items[] = $this->item($depth + 1);
        }

        return $items;
    }

    private function map(int $count, int $depth): CborMap
    {
        if ($count > self::MAX_ITEMS) {
            throw new PasskeyFailure('cbor_items');
        }
        $entries = [];
        for ($i = 0; $i < $count; $i++) {
            $key = $this->item($depth + 1);
            $name = match (true) {
                is_int($key) => 'i:'.$key,
                is_string($key) => 't:'.$key,
                default => throw new PasskeyFailure('cbor_key'),
            };
            if (array_key_exists($name, $entries)) {
                throw new PasskeyFailure('cbor_duplicate');
            }
            $entries[$name] = $this->item($depth + 1);
        }

        return new CborMap($entries);
    }

    private function byte(): int
    {
        return ord($this->take(1));
    }

    private function take(int $count): string
    {
        if ($count < 0 || $this->offset + $count > $this->length) {
            throw new PasskeyFailure('cbor_truncated');
        }
        $chunk = mb_substr($this->data, $this->offset, $count, '8bit');
        $this->offset += $count;

        return $chunk;
    }
}
