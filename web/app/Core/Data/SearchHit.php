<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;

final readonly class SearchHit
{
    public const MODES = ['fts', 'fuzzy'];

    /** @param 'fts'|'fuzzy' $match */
    public function __construct(
        public PasteMeta $paste,
        public ?Snippet $snippet,
        public string $match,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        if (! array_key_exists('snippet', $data)) {
            throw CoreUnavailable::malformed('snippet');
        }

        return new self(
            PasteMeta::fromArray($data),
            Snippet::fromJson($data['snippet']),
            Json::enum($data, 'match', self::MODES),
        );
    }

    /**
     * @param  list<mixed>  $items
     * @return list<self>
     */
    public static function listFrom(array $items): array
    {
        return array_map(static fn (mixed $item): self => self::fromArray(Json::asObject($item, 'item')), $items);
    }
}
