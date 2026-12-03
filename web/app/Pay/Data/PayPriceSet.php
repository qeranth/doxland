<?php

declare(strict_types=1);

namespace App\Pay\Data;

use App\Support\Internal\Reader;
use Carbon\CarbonImmutable;

final readonly class PayPriceSet
{
    public function __construct(
        public int $version,
        public int $richUsdCents,
        public int $eliteUsdCents,
        public int $starsPerUsd,
        public CarbonImmutable $createdAt,
        public ?string $createdBy,
        public string $reason,
    ) {}

    public static function from(Reader $r): self
    {
        $r->require(['version', 'rich_usd_cents', 'elite_usd_cents', 'stars_per_usd', 'created_at', 'created_by', 'reason']);
        $rich = $r->int('rich_usd_cents', 100, 100_000);
        $elite = $r->int('elite_usd_cents', 200, 200_000);
        if ($elite < $rich + 100) {
            $r->fail('elite_usd_cents');
        }

        return new self(
            $r->int('version', 1),
            $rich,
            $elite,
            $r->int('stars_per_usd', 50, 500),
            $r->time('created_at'),
            $r->nullableString('created_by', Reader::UUID, 36),
            $r->text('reason', 500),
        );
    }
}
