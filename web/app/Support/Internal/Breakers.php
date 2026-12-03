<?php

declare(strict_types=1);

namespace App\Support\Internal;

use InvalidArgumentException;

final readonly class Breakers
{
    public function __construct(
        public CircuitBreaker $core,
        public CircuitBreaker $pay,
        public CircuitBreaker $tg,
    ) {
        if ($core->service !== 'core' || $pay->service !== 'pay' || $tg->service !== 'tg') {
            throw new InvalidArgumentException('Breakers must be core, pay and tg in that order.');
        }
    }

    /** @return array<string, CircuitBreaker> */
    public function all(): array
    {
        return ['core' => $this->core, 'pay' => $this->pay, 'tg' => $this->tg];
    }
}
