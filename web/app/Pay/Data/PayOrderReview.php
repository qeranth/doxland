<?php

declare(strict_types=1);

namespace App\Pay\Data;

use App\Support\Internal\Reader;

final readonly class PayOrderReview
{
    /**
     * @param  value-of<PayReviewItem::KINDS>  $kind
     * @param  value-of<PayReviewItem::STATES>  $state
     */
    public function __construct(
        public string $kind,
        public string $state,
    ) {}

    public static function from(Reader $r): self
    {
        $r->require(['kind', 'state']);

        return new self($r->enum('kind', PayReviewItem::KINDS), $r->enum('state', PayReviewItem::STATES));
    }
}
