<?php

declare(strict_types=1);

namespace App\Pay\Data;

use App\Support\Internal\Reader;
use Carbon\CarbonImmutable;

final readonly class PayOrderSummary
{
    /**
     * @param  'rich'|'elite'|'upgrade'  $product
     * @param  'crypto'|'stars'|'credit'  $method
     * @param  value-of<PayOrder::STATES>  $state
     * @param  'USD'|'XTR'  $currency
     */
    public function __construct(
        public string $ref,
        public string $product,
        public string $method,
        public string $state,
        public int $price,
        public string $currency,
        public CarbonImmutable $createdAt,
        public ?CarbonImmutable $settledAt,
        public ?string $userId = null,
    ) {}

    public static function from(Reader $r, bool $admin = false): self
    {
        $r->require($admin ? ['ref', 'user_id', 'product', 'method', 'state', 'price', 'currency', 'created_at', 'settled_at']
            : ['ref', 'product', 'method', 'state', 'price', 'currency', 'created_at', 'settled_at']);
        $method = $r->enum('method', PayOrder::METHODS);
        $currency = $r->enum('currency', PayOrder::CURRENCIES);
        $state = $r->enum('state', PayOrder::STATES);
        $settledAt = $r->nullableTime('settled_at');
        if (($method === 'stars') !== ($currency === 'XTR') || in_array($state, PayOrder::OPEN_STATES, true) !== ($settledAt === null)) {
            $r->fail('order');
        }

        return new self(
            $r->string('ref', Chains::REF),
            $r->enum('product', PayProduct::CODES),
            $method,
            $state,
            $r->int('price', 1, 100_000_000),
            $currency,
            $r->time('created_at'),
            $settledAt,
            $admin ? $r->string('user_id', Reader::UUID) : null,
        );
    }
}
