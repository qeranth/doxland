<?php

declare(strict_types=1);

namespace App\Pay\Data;

use App\Support\Internal\Reader;
use Carbon\CarbonImmutable;

final readonly class PayStarsPayment
{
    public const STATES = ['credited', 'refund_requested', 'refunded', 'auto_refund', 'auto_refunded'];

    /** @param value-of<self::STATES> $state */
    public function __construct(
        public string $id,
        public string $chargeId,
        public string $orderRef,
        public string $userId,
        public int $payerTgId,
        public int $stars,
        public string $state,
        public CarbonImmutable $receivedAt,
        public ?PayStarsRefund $refund,
    ) {}

    public static function from(Reader $r): self
    {
        $r->require(['id', 'charge_id', 'order_ref', 'user_id', 'payer_tg_id', 'stars', 'state', 'received_at', 'refund']);
        $refund = $r->nullableObject('refund');

        return new self(
            $r->string('id', Reader::UUID),
            $r->string('charge_id', '/\A[A-Za-z0-9_.:-]{1,128}\z/', 128),
            $r->string('order_ref', Chains::REF, 16),
            $r->string('user_id', Reader::UUID),
            $r->int('payer_tg_id', 1, 9_007_199_254_740_992),
            $r->int('stars', 1, 100_000),
            $r->enum('state', self::STATES),
            $r->time('received_at'),
            $refund === null ? null : PayStarsRefund::from($refund),
        );
    }
}
