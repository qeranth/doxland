<?php

declare(strict_types=1);

namespace App\Pay\Data;

use App\Support\Internal\Reader;
use Carbon\CarbonImmutable;

final readonly class PayCreditEntry
{
    public const KINDS = ['credit.reserve', 'credit.release', 'payment.credit', 'order.fulfil', 'order.to_credit', 'credit.refund',
        'credit.forfeit', 'order.unfulfil'];

    /** @param value-of<self::KINDS> $kind */
    public function __construct(
        public CarbonImmutable $at,
        public string $kind,
        public int $amountCents,
        public ?string $orderRef,
    ) {}

    public static function from(Reader $r): self
    {
        $r->require(['at', 'kind', 'amount_cents', 'order_ref']);
        $amount = $r->int('amount_cents', -100_000_000_000, 100_000_000_000);
        if ($amount === 0) {
            $r->fail('amount_cents');
        }

        return new self($r->time('at'), $r->enum('kind', self::KINDS), $amount, $r->nullableString('order_ref', Chains::REF, 16));
    }
}
