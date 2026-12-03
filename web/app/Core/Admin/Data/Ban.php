<?php

declare(strict_types=1);

namespace App\Core\Admin\Data;

use App\Core\Data\Json;
use Carbon\CarbonImmutable;

final readonly class Ban
{
    public const KINDS = ['user', 'ip'];

    public function __construct(
        public string $id,
        public string $kind,
        public string $subject,
        public string $reason,
        public string $createdBy,
        public CarbonImmutable $createdAt,
        public ?CarbonImmutable $expiresAt,
        public ?CarbonImmutable $liftedAt,
        public ?string $liftedBy,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        $kind = Json::enum($data, 'kind', self::KINDS);
        $subject = Json::string($data, 'subject', $kind === 'user' ? Json::UUID : '/\A[0-9a-f]{32}\z/');

        return new self(
            id: Json::string($data, 'id', Json::UUID),
            kind: $kind,
            subject: $subject,
            reason: Json::string($data, 'reason', null, 500),
            createdBy: Json::string($data, 'created_by', Json::UUID),
            createdAt: Json::time($data, 'created_at'),
            expiresAt: Json::nullableTime($data, 'expires_at'),
            liftedAt: Json::nullableTime($data, 'lifted_at'),
            liftedBy: Json::nullableString($data, 'lifted_by', Json::UUID),
        );
    }

    /**
     * @param  list<mixed>  $items
     * @return list<self>
     */
    public static function listFrom(array $items): array
    {
        return array_map(static fn (mixed $item): self => self::fromArray(Json::asObject($item, 'ban')), $items);
    }
}
