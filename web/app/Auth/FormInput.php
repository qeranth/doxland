<?php

declare(strict_types=1);

namespace App\Auth;

use Illuminate\Http\Request;

final class FormInput
{
    public static function string(Request $request, string $key, int $maxBytes = 1024): ?string
    {
        $value = $request->input($key);
        if (! is_string($value) || mb_strlen($value, '8bit') > $maxBytes || ! mb_check_encoding($value, 'UTF-8')) {
            return null;
        }

        return $value;
    }

    public static function line(Request $request, string $key, int $minChars, int $maxChars): ?string
    {
        $value = $request->input($key);
        if ($value === null && $minChars === 0) {
            return '';
        }
        $value = self::string($request, $key, $maxChars * 4);
        if ($value === null) {
            return null;
        }
        $value = trim($value);
        $length = mb_strlen($value);
        if ($length < $minChars || $length > $maxChars || preg_match('/[\p{Cc}\x{061C}\x{200E}\x{200F}\x{2028}-\x{202E}\x{2066}-\x{2069}]/u', $value) === 1) {
            return null;
        }

        return $value;
    }

    /**
     * @template T of string
     *
     * @param  list<T>  $allowed
     * @return T|null
     */
    public static function choice(Request $request, string $key, array $allowed): ?string
    {
        $value = $request->input($key);
        foreach ($allowed as $candidate) {
            if ($value === $candidate) {
                return $candidate;
            }
        }

        return null;
    }

    public static function confirmed(Request $request): bool
    {
        return $request->input('confirm') === '1';
    }
}
