<?php

declare(strict_types=1);

namespace App\Api;

use App\Auth\WebAuthn\JsonObject;
use App\Auth\WebAuthn\PasskeyFailure;
use App\Auth\WebAuthn\StrictJson;
use Illuminate\Http\Request;

final class Body
{
    public const MAX_DEPTH = 8;

    /**
     * @param  list<string>  $allowed
     * @return array<string, mixed>
     */
    public static function object(Request $request, array $allowed, int $maxBytes = 65_536): array
    {
        $raw = $request->getContent();
        if ($raw === '') {
            return [];
        }
        try {
            $members = StrictJson::object($raw, $maxBytes, self::MAX_DEPTH);
        } catch (PasskeyFailure $failure) {
            throw $failure->reason === 'json_size' && mb_strlen($raw, '8bit') > $maxBytes ? ApiError::tooLarge() : ApiError::badRequest();
        }
        $unknown = array_values(array_diff(array_keys($members), $allowed));
        if ($unknown !== []) {
            $fields = [];
            foreach ($unknown as $name) {
                $fields[preg_match(ApiError::FIELD, $name) === 1 ? $name : 'unknown'] = ['unknown'];
            }

            throw ApiError::invalid($fields);
        }
        $out = [];
        foreach ($members as $key => $value) {
            $out[$key] = self::plain($value);
        }

        return $out;
    }

    private static function plain(mixed $value): mixed
    {
        if ($value instanceof JsonObject) {
            $out = [];
            foreach ($value->members as $key => $member) {
                $out[$key] = self::plain($member);
            }

            return $out;
        }
        if (is_array($value)) {
            return array_map(self::plain(...), $value);
        }

        return $value;
    }

    /** @param array<string, mixed> $body */
    public static function string(array $body, string $key, int $maxChars, bool $required = true): ?string
    {
        $value = $body[$key] ?? null;
        if ($value === null) {
            if ($required) {
                throw ApiError::field($key, 'required');
            }

            return null;
        }
        if (! is_string($value) || ! mb_check_encoding($value, 'UTF-8')) {
            throw ApiError::field($key, 'invalid');
        }
        if (mb_strlen($value) > $maxChars) {
            throw ApiError::field($key, 'too_long');
        }

        return $value;
    }

    /** @param array<string, mixed> $body */
    public static function bool(array $body, string $key): ?bool
    {
        $value = $body[$key] ?? null;
        if ($value !== null && ! is_bool($value)) {
            throw ApiError::field($key, 'invalid');
        }

        return $value;
    }

    /**
     * @param  array<string, mixed>  $body
     * @return list<string>
     */
    public static function strings(array $body, string $key, int $maxItems, int $maxChars): array
    {
        $value = $body[$key] ?? null;
        if (! is_array($value) || ! array_is_list($value) || $value === []) {
            throw ApiError::field($key, 'required');
        }
        if (count($value) > $maxItems) {
            throw ApiError::field($key, 'too_many');
        }
        $out = [];
        foreach ($value as $item) {
            if (! is_string($item) || $item === '' || mb_strlen($item, '8bit') > $maxChars) {
                throw ApiError::field($key, 'invalid');
            }
            $out[] = $item;
        }

        return $out;
    }
}
