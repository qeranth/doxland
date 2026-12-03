<?php

declare(strict_types=1);

namespace App\Keyd;

use LogicException;

final class KeyNotSerializable extends LogicException
{
    public function __construct()
    {
        parent::__construct('Key material is never serialized.');
    }
}
