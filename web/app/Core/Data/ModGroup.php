<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;

final readonly class ModGroup
{
    public const STATES = ['active', 'deleted', 'closed'];

    public const DAYS = 30;

    public const MAX_PER_DAY = 1_000_000;

    /**
     * @param  'group'|'crew'  $family
     * @param  'active'|'deleted'|'closed'  $state
     * @param  list<int>  $perDay
     */
    public function __construct(
        public string $gid,
        public string $family,
        public ?string $crewTag,
        public string $state,
        public int $members,
        public string $createdDay,
        public int $reportsOpen,
        public array $perDay,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        Json::exact($data, ['gid', 'family', 'crew_tag', 'state', 'members', 'created_day', 'reports_open', 'messages_per_day'], 'mod_group');
        $family = Json::enum($data, 'family', GroupSummary::FAMILIES);
        $tag = Json::nullableString($data, 'crew_tag', UserRef::CREW_TAG);
        if (($family === 'crew') !== ($tag !== null)) {
            throw CoreUnavailable::malformed('mod_group');
        }
        $days = Json::list($data, 'messages_per_day');
        if (count($days) !== self::DAYS) {
            throw CoreUnavailable::malformed('messages_per_day');
        }
        $perDay = [];
        foreach ($days as $count) {
            if (! is_int($count) || $count < 0 || $count > self::MAX_PER_DAY) {
                throw CoreUnavailable::malformed('messages_per_day');
            }
            $perDay[] = $count;
        }

        return new self(
            Json::string($data, 'gid', GroupSummary::GID),
            $family,
            $tag,
            Json::enum($data, 'state', self::STATES),
            Json::int($data, 'members', 0, GroupSummary::MAX_MEMBERS),
            Json::string($data, 'created_day', Friend::DAY),
            Json::int($data, 'reports_open', 0, 1_000_000),
            $perDay,
        );
    }

    /**
     * @param  list<mixed>  $items
     * @return list<self>
     */
    public static function listFrom(array $items, int $max): array
    {
        if (count($items) > $max) {
            throw CoreUnavailable::malformed('items');
        }

        return array_map(static fn (mixed $item): self => self::fromArray(Json::asObject($item, 'mod_group')), $items);
    }
}
