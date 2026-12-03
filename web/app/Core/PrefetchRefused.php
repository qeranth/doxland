<?php

declare(strict_types=1);

namespace App\Core;

use RuntimeException;

final class PrefetchRefused extends RuntimeException
{
    public const CODE = 'prefetch_refused';

    public function __construct()
    {
        parent::__construct('core refused a read made for a prefetch');
    }
}
