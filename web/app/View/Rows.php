<?php

declare(strict_types=1);

namespace App\View;

final class Rows
{
    public const MAX = 100;

    /** @return list<mixed> */
    public static function items(mixed $page): array
    {
        $items = data_get($page, 'items') ?? $page;
        if (! is_iterable($items)) {
            return [];
        }
        $out = [];
        foreach ($items as $item) {
            if (count($out) >= self::MAX) {
                break;
            }
            $out[] = $item;
        }

        return $out;
    }
}
