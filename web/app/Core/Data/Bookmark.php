<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;
use Carbon\CarbonImmutable;

final readonly class Bookmark
{
    public const MAX_PER_USER = 1000;

    public function __construct(
        public string $pasteId,
        public CarbonImmutable $createdAt,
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

        return new self($pasteId, Json::time($data, 'created_at'), $paste);
    }

    /**
     * @param  list<mixed>  $items
     * @return list<self>
     */
    public static function listFrom(array $items): array
    {
        return array_map(static fn (mixed $item): self => self::fromArray(Json::asObject($item, 'bookmark')), $items);
    }
}
