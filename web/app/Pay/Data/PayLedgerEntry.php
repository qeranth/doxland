<?php

declare(strict_types=1);

namespace App\Pay\Data;

use App\Support\Internal\Reader;

final readonly class PayLedgerEntry
{
    /** @param 'USD'|'XTR' $currency */
    public function __construct(
        public string $account,
        public string $currency,
        public int $amount,
    ) {}

    public static function from(Reader $r): self
    {
        $r->require(['account', 'currency', 'amount']);
        $amount = $r->int('amount', -100_000_000_000, 100_000_000_000);
        if ($amount === 0) {
            $r->fail('amount');
        }

        return new self(
            $r->string('account', '/\A[a-z]+(:[A-Za-z0-9.-]{1,40}){1,2}\z/', 90),
            $r->enum('currency', PayOrder::CURRENCIES),
            $amount,
        );
    }
}
