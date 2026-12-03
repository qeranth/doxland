<?php

declare(strict_types=1);

namespace App\Pay\Data;

use App\Support\Internal\Reader;

final readonly class PayMethods
{
    public function __construct(
        public PayCryptoMethod $crypto,
        public PayMethodSwitch $stars,
        public PayMethodSwitch $credit,
    ) {}

    public static function from(Reader $r): self
    {
        $r->require(['crypto', 'stars', 'credit']);

        return new self(
            PayCryptoMethod::from($r->object('crypto')),
            PayMethodSwitch::from($r->object('stars')),
            PayMethodSwitch::from($r->object('credit')),
        );
    }
}
