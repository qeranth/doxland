<?php

declare(strict_types=1);

namespace App\Pay\Data;

use App\Support\Internal\Reader;

final readonly class PayMethodSwitch
{
    public function __construct(public bool $enabled) {}

    public static function from(Reader $r): self
    {
        return new self($r->require(['enabled'])->bool('enabled'));
    }
}
