<?php

declare(strict_types=1);

namespace App\Pay\Data;

use App\Support\Internal\Reader;

final readonly class PayCryptoMethod
{
    /** @param list<PayNetwork> $networks */
    public function __construct(
        public bool $enabled,
        public array $networks,
    ) {}

    public static function from(Reader $r): self
    {
        $r->require(['enabled', 'networks']);
        $networks = array_map(PayNetwork::from(...), $r->objects('networks', count(Chains::NETWORKS)));
        $codes = array_map(static fn (PayNetwork $network): string => $network->code, $networks);
        if (count(array_unique($codes)) !== count($codes)) {
            $r->fail('networks');
        }

        return new self($r->bool('enabled'), $networks);
    }
}
