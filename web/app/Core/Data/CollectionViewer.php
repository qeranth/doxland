<?php

declare(strict_types=1);

namespace App\Core\Data;

final readonly class CollectionViewer
{
    public function __construct(
        public bool $isOwner,
        public bool $isStaff,
        public bool $canReport,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        $isOwner = Json::bool($data, 'is_owner');

        return new self($isOwner, Json::bool($data, 'is_staff'), ! $isOwner && Json::bool($data, 'can_report'));
    }
}
