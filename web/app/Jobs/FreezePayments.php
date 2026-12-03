<?php

declare(strict_types=1);

namespace App\Jobs;

final class FreezePayments extends PaymentFreeze
{
    protected function frozen(): bool
    {
        return true;
    }
}
