<?php

declare(strict_types=1);

namespace Tests\Support;

final readonly class RawCbor
{
    public function __construct(public string $bytes) {}
}
