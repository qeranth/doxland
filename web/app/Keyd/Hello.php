<?php

declare(strict_types=1);

namespace App\Keyd;

final readonly class Hello
{
    public function __construct(
        public bool $unsealed,
        public int $principal,
        public int $currentGeneration,
        public int $keyringRevision,
        public int $ipEpoch,
        public int $cacheEpoch,
    ) {}
}
