<?php

declare(strict_types=1);

namespace App\Keyd;

enum Domain: int
{
    case User = 0x20;
    case Audit = 0x21;

    public const FIRST = 0x20;

    public const LAST = 0x3F;

    public const REF = '/\A[0-9A-Za-z_.\/:-]{1,64}\z/';
}
