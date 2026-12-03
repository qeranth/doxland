<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;
use Carbon\CarbonImmutable;

final readonly class CollectionItem
{
    public function __construct(
        public int $position,
        public string $pasteId,
        public string $note,
        public CarbonImmutable $addedAt,
        public ?PasteMeta $paste,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        $pasteId = Json::string($data, 'paste_id', Json::PASTE_ID);
        if (! array_key_exists('paste', $data)) {
            throw CoreUnavailable::malformed('paste');
        }
        $paste = $data['paste'] === null ? null : PasteMeta::fromArray(Json::object($data, 'paste'));
        if ($paste !== null && $paste->id !== $pasteId) {
            throw CoreUnavailable::malformed('paste');
        }

        return new self(
            Json::int($data, 'position', 1, Collection::MAX_ITEMS),
            $pasteId,
            Json::string($data, 'note', null, Collection::NOTE_MAX),
            Json::time($data, 'added_at'),
            $paste,
        );
    }

    /**
     * @param  list<mixed>  $items
     * @return list<self>
     */
    public static function listFrom(array $items): array
    {
        if (count($items) > Collection::MAX_ITEMS) {
            throw CoreUnavailable::malformed('items');
        }

        return array_map(static fn (mixed $item): self => self::fromArray(Json::asObject($item, 'item')), $items);
    }
}
