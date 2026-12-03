<?php

declare(strict_types=1);

namespace App\Core\Data\Intel;

use App\Core\CoreUnavailable;
use App\Core\Data\Json;

final readonly class ListBlock implements Block
{
    /** @param list<ListItem> $items */
    public function __construct(
        private int $from,
        private int $to,
        public bool $ordered,
        public ?int $start,
        public array $items,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data, Scope $scope): self
    {
        Json::exact($data, ['type', 'from', 'to', 'ordered', 'start', 'items'], 'list');
        [$from, $to] = $scope->range($data);
        $ordered = Json::bool($data, 'ordered');
        if (! $ordered && $data['start'] !== null) {
            throw CoreUnavailable::malformed('start');
        }
        $start = $data['start'] === null ? null : Json::int($data, 'start', 0, Limits::LIST_START_MAX);
        $raw = Json::list($data, 'items');
        if ($raw === [] || count($raw) > Limits::LIST_ITEMS_MAX) {
            throw CoreUnavailable::malformed('items');
        }
        $items = [];
        $next = $from;
        foreach ($raw as $entry) {
            if ($next > $to) {
                throw CoreUnavailable::malformed('items');
            }
            $item = ListItem::fromArray(Json::asObject($entry, 'items'), $scope, $next, $to);
            $next = $item->to + 1;
            $items[] = $item;
        }

        return new self($from, $to, $ordered, $start, $items);
    }

    public function from(): int
    {
        return $this->from;
    }

    public function to(): int
    {
        return $this->to;
    }
}
