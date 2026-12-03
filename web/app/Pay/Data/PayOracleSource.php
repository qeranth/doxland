<?php

declare(strict_types=1);

namespace App\Pay\Data;

use App\Support\Internal\Reader;

final readonly class PayOracleSource
{
    public const SOURCES = ['coinbase', 'kraken', 'binance', 'coingecko'];

    /** @param 'coinbase'|'kraken'|'binance'|'coingecko' $source */
    public function __construct(
        public string $source,
        public ?int $rateE8,
        public int $ageSeconds,
        public bool $accepted,
    ) {}

    public static function from(Reader $r): self
    {
        $r->require(['source', 'rate_e8', 'age_seconds', 'accepted']);

        return new self(
            $r->enum('source', self::SOURCES),
            $r->nullableInt('rate_e8', 1, 100_000_000_000_000_000),
            $r->int('age_seconds', 0, 31_622_400),
            $r->bool('accepted'),
        );
    }
}
