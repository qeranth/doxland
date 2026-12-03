<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;

final readonly class TrendingItem
{
    public function __construct(
        public int $rank,
        public float $score,
        public int $uniques,
        public PasteMeta $paste,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        $score = $data['score'] ?? null;
        if (is_int($score)) {
            $score = (float) $score;
        }
        if (! is_float($score) || ! is_finite($score) || $score <= 0.0 || $score >= 1_000_000.0) {
            throw CoreUnavailable::malformed('score');
        }

        return new self(
            Json::int($data, 'rank', 1, TrendingPage::MAX_ITEMS),
            $score,
            Json::int($data, 'uniques', 1, 2000),
            PasteMeta::fromArray(Json::object($data, 'paste')),
        );
    }

    public function showable(): bool
    {
        return $this->paste->isListable() && ! $this->paste->hasPassword && ! $this->paste->isEphemeral();
    }
}
