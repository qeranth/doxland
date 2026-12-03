<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;
use Carbon\CarbonImmutable;

final readonly class TrendingPage
{
    public const MAX_ITEMS = 100;

    /** @param list<TrendingItem> $items */
    public function __construct(
        public ?CarbonImmutable $computedAt,
        public array $items,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data, int $limit): self
    {
        $items = Json::list($data, 'items');
        if (count($items) > min($limit, self::MAX_ITEMS)) {
            throw CoreUnavailable::malformed('items');
        }
        $parsed = [];
        $previous = 0;
        $seen = [];
        foreach ($items as $item) {
            $entry = TrendingItem::fromArray(Json::asObject($item, 'item'));
            if ($entry->rank <= $previous || isset($seen[$entry->paste->id])) {
                throw CoreUnavailable::malformed('rank');
            }
            $previous = $entry->rank;
            $seen[$entry->paste->id] = true;
            if ($entry->showable()) {
                $parsed[] = $entry;
            }
        }
        $computedAt = Json::nullableTime($data, 'computed_at');
        if ($computedAt === null && $items !== []) {
            throw CoreUnavailable::malformed('computed_at');
        }

        return new self($computedAt, $parsed);
    }
}
