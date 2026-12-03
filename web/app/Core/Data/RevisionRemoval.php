<?php

declare(strict_types=1);

namespace App\Core\Data;

use Carbon\CarbonImmutable;

final readonly class RevisionRemoval
{
    /** @param 'owner'|'staff' $by */
    public function __construct(
        public CarbonImmutable $at,
        public string $by,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        return new self(Json::time($data, 'at'), Json::enum($data, 'by', Revision::REMOVERS));
    }
}
