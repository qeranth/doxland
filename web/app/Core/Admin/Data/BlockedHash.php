<?php

declare(strict_types=1);

namespace App\Core\Admin\Data;

use App\Core\Data\Json;
use Carbon\CarbonImmutable;

final readonly class BlockedHash
{
    public const KINDS = ['exact', 'normalized'];

    public function __construct(
        public string $id,
        public string $kind,
        public string $hash,
        public string $reason,
        public ?string $sourcePaste,
        public string $createdBy,
        public CarbonImmutable $createdAt,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        return new self(
            id: Json::string($data, 'id', Json::UUID),
            kind: Json::enum($data, 'kind', self::KINDS),
            hash: Json::string($data, 'hash', '/\A[0-9a-f]{64}\z/'),
            reason: Json::string($data, 'reason', null, 500),
            sourcePaste: Json::nullableString($data, 'source_paste', Json::PASTE_ID),
            createdBy: Json::string($data, 'created_by', Json::UUID),
            createdAt: Json::time($data, 'created_at'),
        );
    }

    /**
     * @param  list<mixed>  $items
     * @return list<self>
     */
    public static function listFrom(array $items): array
    {
        return array_map(static fn (mixed $item): self => self::fromArray(Json::asObject($item, 'entry')), $items);
    }
}
