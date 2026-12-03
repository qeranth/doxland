<?php

declare(strict_types=1);

namespace App\Social;

final readonly class DirectorySync
{
    public function __construct(
        public int $pushed,
        public int $failed,
        public bool $more,
    ) {}
}
