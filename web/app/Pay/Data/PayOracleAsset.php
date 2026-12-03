<?php

declare(strict_types=1);

namespace App\Pay\Data;

use App\Support\Internal\Reader;
use Carbon\CarbonImmutable;

final readonly class PayOracleAsset
{
    public const STATES = ['live', 'stale', 'disagree', 'depeg'];

    /**
     * @param  'live'|'stale'|'disagree'|'depeg'  $state
     * @param  list<PayOracleSource>  $sources
     */
    public function __construct(
        public string $asset,
        public string $state,
        public ?int $medianE8,
        public ?int $dispersionBps,
        public ?CarbonImmutable $computedAt,
        public array $sources,
    ) {}

    public static function from(Reader $r): self
    {
        $r->require(['asset', 'state', 'median_e8', 'dispersion_bps', 'computed_at', 'sources']);
        $sources = array_map(PayOracleSource::from(...), $r->objects('sources', 4));
        $names = array_map(static fn (PayOracleSource $source): string => $source->source, $sources);
        $median = $r->nullableInt('median_e8', 1, 100_000_000_000_000_000);
        $computedAt = $r->nullableTime('computed_at');
        if (count(array_unique($names)) !== count($names) || ($median === null) !== ($computedAt === null)) {
            $r->fail('sources');
        }

        return new self(
            $r->enum('asset', Chains::ASSETS),
            $r->enum('state', self::STATES),
            $median,
            $r->nullableInt('dispersion_bps', 0, 1_000_000),
            $computedAt,
            $sources,
        );
    }
}
