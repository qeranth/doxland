<?php

declare(strict_types=1);

namespace App\Pay\Data;

use App\Support\Internal\Reader;

final readonly class PayPriceChange
{
    /** @param 'rich'|'elite'|'upgrade' $code */
    public function __construct(
        public string $code,
        public int $oldCents,
        public int $newCents,
        public int $oldStars,
        public int $newStars,
    ) {}

    public static function from(Reader $r): self
    {
        $r->require(['code', 'usd_cents_old', 'usd_cents_new', 'stars_old', 'stars_new']);

        return new self(
            $r->enum('code', PayProduct::CODES),
            $r->int('usd_cents_old', 1, 10_000_000),
            $r->int('usd_cents_new', 1, 10_000_000),
            $r->int('stars_old', 1, 1_000_000),
            $r->int('stars_new', 1, 1_000_000),
        );
    }
}
