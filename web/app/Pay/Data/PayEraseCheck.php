<?php

declare(strict_types=1);

namespace App\Pay\Data;

use App\Support\Internal\Reader;

final readonly class PayEraseCheck
{
    public function __construct(
        public bool $blocking,
        public int $creditCents,
        public int $openOrders,
    ) {}

    public static function from(Reader $r): self
    {
        $r->require(['blocking', 'credit_cents', 'open_orders']);

        return new self($r->bool('blocking'), $r->int('credit_cents', 0, 100_000_000_000), $r->int('open_orders', 0, 1000));
    }
}
