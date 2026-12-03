<?php

declare(strict_types=1);

namespace App\Pay\Data;

use App\Support\Internal\Reader;

final readonly class PayCatalogAccount
{
    /** @param 'none'|'rich'|'elite' $rank */
    public function __construct(
        public string $rank,
        public int $creditCents,
        public int $openOrders,
        public bool $frozen,
    ) {}

    public static function from(Reader $r): self
    {
        $r->require(['rank', 'credit_cents', 'open_orders', 'frozen']);

        return new self(
            $r->nullableEnum('rank', PayAccount::RANKS) ?? 'none',
            $r->int('credit_cents', 0, 100_000_000_000),
            $r->int('open_orders', 0, 1000),
            $r->bool('frozen'),
        );
    }

    public function displayRank(): ?string
    {
        return $this->rank === 'none' ? null : $this->rank;
    }
}
