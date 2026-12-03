<?php

declare(strict_types=1);

namespace App\View;

final class Text
{
    /** @param array<string, string|int> $replace */
    public static function get(string $key, array $replace = []): string
    {
        $line = __($key, $replace);

        return is_string($line) ? $line : $key;
    }

    /** @param array<string, string|int> $replace */
    public static function choice(string $key, int $count, array $replace = []): string
    {
        return trans_choice($key, $count, $replace);
    }
}
