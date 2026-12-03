<?php

declare(strict_types=1);

namespace App\Auth;

use Illuminate\Support\Facades\Lang;

final class Text
{
    /** @param array<string, string|int> $replace */
    public static function get(string $key, array $replace = []): string
    {
        $text = __($key, $replace);

        return is_string($text) ? $text : $key;
    }

    public static function code(string $code): string
    {
        foreach (['common.errors.codes.', 'validation.codes.'] as $prefix) {
            if (Lang::has($prefix.$code)) {
                $text = self::get($prefix.$code);
                if (! str_contains($text, ':')) {
                    return $text;
                }
            }
        }

        return self::get('validation.codes.not_allowed');
    }

    public static function forCode(string $prefix, ?string $code, string $fallbackKey): string
    {
        return $code !== null && Lang::has($prefix.$code) ? self::get($prefix.$code) : self::get($fallbackKey);
    }
}
