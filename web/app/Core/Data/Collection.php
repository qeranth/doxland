<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;
use Carbon\CarbonImmutable;

final readonly class Collection
{
    public const STATUSES = ['active', 'hidden'];

    public const MAX_ITEMS = 500;

    public const MAX_PER_USER = 100;

    public const TITLE_MAX = 120;

    public const DESCRIPTION_MAX = 1000;

    public const NOTE_MAX = 200;

    public const VISIBILITIES = ['public', 'unlisted', 'private'];

    /**
     * @param  'public'|'unlisted'|'private'  $visibility
     * @param  'active'|'hidden'  $status
     * @param  'rich'|'elite'|null  $ownerRank
     */
    public function __construct(
        public string $id,
        public string $ownerId,
        public string $ownerName,
        public string $title,
        public string $description,
        public string $visibility,
        public string $status,
        public int $items,
        public CarbonImmutable $createdAt,
        public CarbonImmutable $updatedAt,
        public ?CarbonImmutable $statusChangedAt,
        public ?bool $contains = null,
        public ?string $ownerRank = null,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        $status = Json::enum($data, 'status', self::STATUSES);
        $statusChangedAt = Json::nullableTime($data, 'status_changed_at');
        $createdAt = Json::time($data, 'created_at');
        $updatedAt = Json::time($data, 'updated_at');
        if (($status === 'hidden') !== ($statusChangedAt !== null) || $updatedAt->lessThan($createdAt)) {
            throw CoreUnavailable::malformed('collection');
        }
        $title = Json::string($data, 'title', null, self::TITLE_MAX);
        if ($title === '') {
            throw CoreUnavailable::malformed('title');
        }

        return new self(
            id: Json::string($data, 'id', Json::PASTE_ID),
            ownerId: Json::string($data, 'owner_id', Json::UUID),
            ownerName: Json::string($data, 'owner_name', Json::USERNAME),
            title: $title,
            description: Json::string($data, 'description', null, self::DESCRIPTION_MAX),
            visibility: Json::enum($data, 'visibility', self::VISIBILITIES),
            status: $status,
            items: Json::int($data, 'items', 0, self::MAX_ITEMS),
            createdAt: $createdAt,
            updatedAt: $updatedAt,
            statusChangedAt: $statusChangedAt,
            contains: array_key_exists('contains', $data) ? Json::bool($data, 'contains') : null,
            ownerRank: Rank::optional($data, 'owner_rank'),
        );
    }

    /**
     * @param  list<mixed>  $items
     * @return list<self>
     */
    public static function listFrom(array $items): array
    {
        return array_map(static fn (mixed $item): self => self::fromArray(Json::asObject($item, 'collection')), $items);
    }

    public function isHidden(): bool
    {
        return $this->status === 'hidden';
    }
}
