<?php

declare(strict_types=1);

namespace App\Telegram\Data;

use App\Support\Internal\Reader;

final readonly class TgSwitch
{
    public function __construct(public bool $enabled) {}

    public static function from(Reader $r): self
    {
        return new self($r->require(['enabled'])->bool('enabled'));
    }
}
