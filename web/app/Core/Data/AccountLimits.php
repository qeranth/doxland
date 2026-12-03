<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;

final readonly class AccountLimits
{
    /** @param 'rich'|'elite'|null $rank */
    public function __construct(
        public ?string $rank,
        public RankTier $tier,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        $rank = Json::nullableEnum($data, 'rank', Rank::PAID);
        $tier = RankTier::fromArray(Json::object($data, 'tier'));
        if ($tier->tier !== ($rank ?? 'user')) {
            throw CoreUnavailable::malformed('tier');
        }

        return new self($rank, $tier);
    }
}
