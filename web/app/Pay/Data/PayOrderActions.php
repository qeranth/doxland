<?php

declare(strict_types=1);

namespace App\Pay\Data;

use App\Support\Internal\Reader;

final readonly class PayOrderActions
{
    public function __construct(
        public bool $cancel,
        public bool $remainder,
        public bool $claim,
        public bool $starsLink,
    ) {}

    public static function from(Reader $r): self
    {
        $r->require(['cancel', 'remainder', 'claim', 'stars_link']);

        return new self($r->bool('cancel'), $r->bool('remainder'), $r->bool('claim'), $r->bool('stars_link'));
    }
}
