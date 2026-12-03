<?php

declare(strict_types=1);

namespace App\Pay\Data;

use App\Support\Internal\Reader;

final readonly class PayNetworkXpub
{
    /**
     * @param  'pending'|'active'|'retired'  $state
     * @param  'ok'|'mac_mismatch'|'pin_mismatch'|'pin_missing'  $integrity
     */
    public function __construct(
        public string $fingerprint,
        public string $state,
        public int $nextIndex,
        public int $gapLimit,
        public int $gapUsed,
        public string $integrity,
    ) {}

    public static function from(Reader $r): self
    {
        $r->require(['fingerprint', 'state', 'next_index', 'gap_limit', 'gap_used', 'integrity']);
        $gapLimit = $r->int('gap_limit', 1, 1000);
        $gapUsed = $r->int('gap_used', 0, 1000);
        if ($gapUsed > $gapLimit) {
            $r->fail('gap_used');
        }

        return new self(
            $r->string('fingerprint', Chains::FINGERPRINT, 19),
            $r->enum('state', PayNetworkAddress::STATES),
            $r->int('next_index', 0, 2_147_483_647),
            $gapLimit,
            $gapUsed,
            $r->enum('integrity', PayNetworkAddress::INTEGRITY),
        );
    }
}
