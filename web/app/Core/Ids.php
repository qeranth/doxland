<?php

declare(strict_types=1);

namespace App\Core;

use App\Core\Data\Json;
use App\Core\Data\PhotoSet;
use App\Core\Data\UserRef;

final class Ids
{
    public static function paste(string $id): string
    {
        return preg_match(Json::PASTE_ID, $id) === 1 ? $id : throw CoreFailure::notFound();
    }

    public static function uuid(string $id): string
    {
        return preg_match(Json::UUID, $id) === 1 ? $id : throw CoreFailure::notFound();
    }

    public static function username(string $username): string
    {
        return preg_match(Json::USERNAME, $username) === 1 ? $username : throw CoreFailure::notFound();
    }

    public static function tag(string $tag): string
    {
        return preg_match(UserRef::CREW_TAG, $tag) === 1 ? $tag : throw CoreFailure::notFound();
    }

    public static function att(string $att): string
    {
        return preg_match(PhotoSet::ATT, $att) === 1 ? $att : throw CoreFailure::notFound();
    }

    public static function position(string|int $position): int
    {
        $value = is_int($position) ? $position : (preg_match('/\A(?:[0-9]|[12][0-9]|3[01])\z/', $position) === 1 ? (int) $position : -1);

        return $value >= 0 && $value < PhotoSet::MAX ? $value : throw CoreFailure::notFound();
    }

    /** @return 'thumb'|'medium'|'display'|'full' */
    public static function variant(string $variant): string
    {
        return match ($variant) {
            'thumb' => 'thumb',
            'medium' => 'medium',
            'display' => 'display',
            'full' => 'full',
            default => throw CoreFailure::notFound(),
        };
    }

    /** @return array<string, string|int> */
    public static function page(?string $cursor, int $limit): array
    {
        $query = ['limit' => $limit];
        if ($cursor !== null) {
            if (preg_match(Json::CURSOR, $cursor) !== 1) {
                throw CoreFailure::notFound();
            }
            $query['after'] = $cursor;
        }

        return $query;
    }
}
