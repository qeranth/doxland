<?php

declare(strict_types=1);

namespace App\Auth;

final readonly class ErasureResult
{
    public function __construct(
        public int $deleted,
        public ?int $retryAfter,
        public bool $stuck,
        public bool $paymentPending = false,
    ) {}
}
