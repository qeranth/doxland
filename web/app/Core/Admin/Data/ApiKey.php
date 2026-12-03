<?php

declare(strict_types=1);

namespace App\Core\Admin\Data;

use App\Core\Data\Json;
use Carbon\CarbonImmutable;

final readonly class ApiKey
{
    public function __construct(
        public string $id,
        public string $name,
        public string $prefix,
        public CarbonImmutable $createdAt,
        public ?CarbonImmutable $lastUsedAt,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        return new self(
            id: Json::string($data, 'id', Json::UUID),
            name: Json::string($data, 'name', null, 64),
            prefix: Json::string($data, 'prefix', '/\Adoxland_[0-9A-Za-z]{4}\z/'),
            createdAt: Json::time($data, 'created_at'),
            lastUsedAt: Json::nullableTime($data, 'last_used_at'),
        );
    }

    /**
     * @param  list<mixed>  $items
     * @return list<self>
     */
    public static function listFrom(array $items): array
    {
        return array_map(static fn (mixed $item): self => self::fromArray(Json::asObject($item, 'api_key')), $items);
    }
}
