<?php

declare(strict_types=1);

namespace App\Auth\WebAuthn;

final readonly class CborMap
{
    /** @param array<string, mixed> $entries */
    public function __construct(public array $entries) {}

    /** @param list<int|string> $keys */
    public function hasExactly(array $keys): bool
    {
        if (count($keys) !== count($this->entries)) {
            return false;
        }
        foreach ($keys as $key) {
            if (! array_key_exists(self::name($key), $this->entries)) {
                return false;
            }
        }

        return true;
    }

    public function get(int|string $key): mixed
    {
        return $this->entries[self::name($key)] ?? null;
    }

    public function int(int|string $key): int
    {
        $value = $this->get($key);
        if (! is_int($value)) {
            throw new PasskeyFailure('cose_field');
        }

        return $value;
    }

    public function bytes(int|string $key): string
    {
        $value = $this->get($key);
        if (! $value instanceof CborBytes) {
            throw new PasskeyFailure('cose_field');
        }

        return $value->bytes;
    }

    public function text(int|string $key): string
    {
        $value = $this->get($key);
        if (! is_string($value)) {
            throw new PasskeyFailure('cbor_field');
        }

        return $value;
    }

    private static function name(int|string $key): string
    {
        return is_int($key) ? 'i:'.$key : 't:'.$key;
    }
}
