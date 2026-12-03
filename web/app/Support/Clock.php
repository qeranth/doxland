<?php

declare(strict_types=1);

namespace App\Support;

use Carbon\CarbonImmutable;

final class Clock
{
    public static function now(): float
    {
        return (float) CarbonImmutable::now()->format('U.u');
    }

    public static function nowMs(): int
    {
        return (int) floor(self::now() * 1000);
    }
}
