<?php

declare(strict_types=1);

namespace App\Pay\Data;

use App\Support\Internal\Reader;
use Carbon\CarbonImmutable;

final readonly class PayClaim
{
    public const OUTCOMES = ['matched', 'review', 'not_found', 'not_ours', 'pending'];

    /** @param value-of<self::OUTCOMES>|null $outcome */
    public function __construct(
        public string $id,
        public string $network,
        public string $txid,
        public ?string $outcome,
        public CarbonImmutable $createdAt,
    ) {}

    public static function from(Reader $r): self
    {
        $r->require(['id', 'network', 'txid', 'outcome', 'created_at']);
        $network = $r->enum('network', Chains::NETWORKS);

        return new self(
            $r->string('id', Reader::UUID),
            $network,
            $r->string('txid', Chains::txidPattern($network), 128),
            $r->nullableEnum('outcome', self::OUTCOMES),
            $r->time('created_at'),
        );
    }
}
