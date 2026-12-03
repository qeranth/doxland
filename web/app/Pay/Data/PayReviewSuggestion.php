<?php

declare(strict_types=1);

namespace App\Pay\Data;

use App\Support\Internal\Reader;

final readonly class PayReviewSuggestion
{
    public const MATCHES = ['comment', 'reference', 'address', 'amount', 'value_close', 'claim'];

    /**
     * @param  value-of<PayOrder::STATES>  $state
     * @param  value-of<self::MATCHES>  $match
     */
    public function __construct(
        public string $orderRef,
        public string $userId,
        public string $state,
        public int $dueCents,
        public ?int $valueCents,
        public string $match,
    ) {}

    public static function from(Reader $r): self
    {
        $r->require(['order_ref', 'user_id', 'state', 'due_cents', 'value_cents', 'match']);

        return new self(
            $r->string('order_ref', Chains::REF, 16),
            $r->string('user_id', Reader::UUID),
            $r->enum('state', PayOrder::STATES),
            $r->int('due_cents', 0, 100_000_000),
            $r->nullableInt('value_cents', 0, 100_000_000_000),
            $r->enum('match', self::MATCHES),
        );
    }
}
