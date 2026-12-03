<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;

final class Discovered
{
    /**
     * @param  list<mixed>  $items
     * @return list<PasteMeta>
     */
    public static function list(array $items, int $max): array
    {
        if (count($items) > $max) {
            throw CoreUnavailable::malformed('items');
        }
        $pastes = PasteMeta::listFrom($items);
        foreach ($pastes as $paste) {
            self::check($paste);
        }

        return $pastes;
    }

    public static function check(PasteMeta $paste): PasteMeta
    {
        if ($paste->visibility !== 'public' || $paste->encrypted || $paste->hasPassword || $paste->isEphemeral()
            || $paste->purpose !== null || $paste->status !== 'active') {
            throw CoreUnavailable::malformed('discoverable');
        }

        return $paste;
    }

    /**
     * @param  array<array-key, mixed>  $data
     * @return list<PasteMeta>
     */
    public static function from(array $data, string $key, int $max): array
    {
        return self::list(Json::list($data, $key), $max);
    }
}
