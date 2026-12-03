<?php

declare(strict_types=1);

namespace App\Core;

use RuntimeException;

final class MisconfiguredService extends RuntimeException
{
    public function __construct(public readonly string $variable)
    {
        parent::__construct('Missing or malformed configuration: '.$variable);
    }
}
