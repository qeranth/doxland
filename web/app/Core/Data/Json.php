<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;
use Carbon\CarbonImmutable;
use DateTimeZone;

final class Json
{
    public const UUID = '/\A[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\z/';

    public const PASTE_ID = '/\A[0-9A-Za-z]{12}\z/';

    public const USERNAME = '/\A[a-z0-9_]{3,24}\z/';

    public const CURSOR = '/\A[A-Za-z0-9_-]{16,200}\z/';

    private const TIME = '/\A[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\.[0-9]{1,6})?Z\z/';

    /** @param array<array-key, mixed> $data */
    public static function string(array $data, string $key, ?string $pattern = null, int $maxChars = 4_194_304): string
    {
        $value = $data[$key] ?? null;
        if (! is_string($value) || mb_strlen($value) > $maxChars || ($pattern !== null && preg_match($pattern, $value) !== 1)) {
            throw CoreUnavailable::malformed($key);
        }

        return $value;
    }

    /** @param array<array-key, mixed> $data */
    public static function nullableString(array $data, string $key, ?string $pattern = null, int $maxChars = 4_194_304): ?string
    {
        if (! array_key_exists($key, $data)) {
            throw CoreUnavailable::malformed($key);
        }

        return $data[$key] === null ? null : self::string($data, $key, $pattern, $maxChars);
    }

    /**
     * @template T of string
     *
     * @param  array<array-key, mixed>  $data
     * @param  list<T>  $allowed
     * @return T
     */
    public static function enum(array $data, string $key, array $allowed): string
    {
        $value = $data[$key] ?? null;
        foreach ($allowed as $candidate) {
            if ($value === $candidate) {
                return $candidate;
            }
        }

        throw CoreUnavailable::malformed($key);
    }

    /**
     * @template T of string
     *
     * @param  array<array-key, mixed>  $data
     * @param  list<T>  $allowed
     * @return T|null
     */
    public static function nullableEnum(array $data, string $key, array $allowed): ?string
    {
        if (! array_key_exists($key, $data)) {
            throw CoreUnavailable::malformed($key);
        }

        return $data[$key] === null ? null : self::enum($data, $key, $allowed);
    }

    /** @param array<array-key, mixed> $data */
    public static function bool(array $data, string $key): bool
    {
        $value = $data[$key] ?? null;
        if (! is_bool($value)) {
            throw CoreUnavailable::malformed($key);
        }

        return $value;
    }

    /** @param array<array-key, mixed> $data */
    public static function int(array $data, string $key, int $min = 0, int $max = PHP_INT_MAX): int
    {
        $value = $data[$key] ?? null;
        if (! is_int($value) || $value < $min || $value > $max) {
            throw CoreUnavailable::malformed($key);
        }

        return $value;
    }

    /** @param array<array-key, mixed> $data */
    public static function time(array $data, string $key): CarbonImmutable
    {
        $value = self::string($data, $key, self::TIME, 40);
        $format = str_contains($value, '.') ? 'Y-m-d\TH:i:s.u\Z' : 'Y-m-d\TH:i:s\Z';
        $time = CarbonImmutable::createFromFormat('!'.$format, $value, new DateTimeZone('UTC'));
        if (! $time instanceof CarbonImmutable) {
            throw CoreUnavailable::malformed($key);
        }

        return $time;
    }

    /** @param array<array-key, mixed> $data */
    public static function nullableTime(array $data, string $key): ?CarbonImmutable
    {
        if (! array_key_exists($key, $data)) {
            throw CoreUnavailable::malformed($key);
        }

        return $data[$key] === null ? null : self::time($data, $key);
    }

    /**
     * @param  array<array-key, mixed>  $data
     * @return array<array-key, mixed>
     */
    public static function object(array $data, string $key): array
    {
        $value = $data[$key] ?? null;
        if (! is_array($value) || ($value !== [] && array_is_list($value))) {
            throw CoreUnavailable::malformed($key);
        }

        return $value;
    }

    /**
     * @param  array<array-key, mixed>  $data
     * @return list<mixed>
     */
    public static function list(array $data, string $key): array
    {
        $value = $data[$key] ?? null;
        if (! is_array($value) || ! array_is_list($value)) {
            throw CoreUnavailable::malformed($key);
        }

        return $value;
    }

    /**
     * @param  array<array-key, mixed>  $data
     * @param  list<string>  $keys
     */
    public static function exact(array $data, array $keys, string $what): void
    {
        if (count($data) !== count($keys)) {
            throw CoreUnavailable::malformed($what);
        }
        foreach ($keys as $key) {
            if (! array_key_exists($key, $data)) {
                throw CoreUnavailable::malformed($what);
            }
        }
    }

    /**
     * @return array<array-key, mixed>
     */
    public static function asObject(mixed $value, string $what): array
    {
        if (! is_array($value) || ($value !== [] && array_is_list($value))) {
            throw CoreUnavailable::malformed($what);
        }

        return $value;
    }
}
