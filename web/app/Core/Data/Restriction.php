<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;
use Carbon\CarbonImmutable;

final readonly class Restriction
{
    public function __construct(
        public string $id,
        public string $userId,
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
        $createdAt = Json::time($data, 'created_at');
        $expiresAt = Json::nullableTime($data, 'expires_at');
        $liftedAt = Json::nullableTime($data, 'lifted_at');
        $liftedBy = Json::nullableString($data, 'lifted_by', Json::UUID);
        if (($liftedAt === null) !== ($liftedBy === null) || ($expiresAt !== null && ! $expiresAt->greaterThan($createdAt))) {
            throw CoreUnavailable::malformed('restriction');
        }

        return new self(
            Json::string($data, 'id', Json::UUID),
            Json::string($data, 'user_id', Json::UUID),
            Json::string($data, 'reason', null, 500),
            Json::string($data, 'created_by', Json::UUID),
            $createdAt,
            $expiresAt,
            $liftedAt,
            $liftedBy,
        );
    }

    public function isOpen(): bool
    {
        return $this->liftedAt === null && ($this->expiresAt === null || $this->expiresAt->isFuture());
    }
}
