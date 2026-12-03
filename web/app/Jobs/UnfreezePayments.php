<?php

declare(strict_types=1);

namespace App\Jobs;

final class UnfreezePayments extends PaymentFreeze
{
    protected function frozen(): bool
    {
        return false;
    }
}
