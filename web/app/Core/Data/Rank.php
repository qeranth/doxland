<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;

final class Rank
{
    public const PAID = ['rich', 'elite'];

    /**
     * @param  array<array-key, mixed>  $data
     * @return 'rich'|'elite'|null
     */
    public static function optional(array $data, string $key): ?string
    {
        return array_key_exists($key, $data) ? Json::nullableEnum($data, $key, self::PAID) : null;
    }

    /** @return 'rich'|'elite'|null */
    public static function display(mixed $rank): ?string
    {
        return match ($rank) {
            'rich' => 'rich',
            'elite' => 'elite',
            null, 'none' => null,
            default => throw CoreUnavailable::malformed('rank'),
        };
    }
}
