<?php

declare(strict_types=1);

namespace App\Support;

use RuntimeException;

final class StateFileUnavailable extends RuntimeException
{
    public function __construct(public readonly string $stage)
    {
        parent::__construct('State file unavailable ('.$stage.').');
    }
}
