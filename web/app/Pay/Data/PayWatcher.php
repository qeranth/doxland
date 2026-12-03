<?php

declare(strict_types=1);

namespace App\Pay\Data;

use App\Support\Internal\Reader;
use Carbon\CarbonImmutable;

final readonly class PayWatcher
{
    /**
     * @param  value-of<PayNetwork::STATES>  $state
     * @param  list<PayWatcherEndpoint>  $endpoints
     */
    public function __construct(
        public string $network,
        public string $state,
        public ?int $head,
        public ?int $finalized,
        public ?int $lag,
        public ?CarbonImmutable $lastOkAt,
        public ?string $lastError,
        public array $endpoints,
    ) {}

    public static function from(Reader $r): self
    {
        $r->require(['network', 'state', 'head', 'finalized', 'lag', 'last_ok_at', 'last_error', 'endpoints']);
        $endpoints = array_map(PayWatcherEndpoint::from(...), $r->objects('endpoints', 6));
        $names = array_map(static fn (PayWatcherEndpoint $endpoint): string => $endpoint->name, $endpoints);
        if (count(array_unique($names)) !== count($names)) {
            $r->fail('endpoints');
        }

        return new self(
            $r->enum('network', Chains::NETWORKS),
            $r->enum('state', PayNetwork::STATES),
            $r->nullableInt('head', 0),
            $r->nullableInt('finalized', 0),
            $r->nullableInt('lag', 0),
            $r->nullableTime('last_ok_at'),
            $r->nullableString('last_error', Reader::CODE, 64),
            $endpoints,
        );
    }
}
