<?php

declare(strict_types=1);

namespace App\Pay;

use App\Support\Internal\ServiceUnavailable;

final class PayUnavailable extends ServiceUnavailable
{
    public static function service(): string
    {
        return 'pay';
    }

    public function code(): string
    {
        return $this->reason === 'paused' ? 'payments_paused' : 'payments_unavailable';
    }
}
