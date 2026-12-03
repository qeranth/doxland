<?php

declare(strict_types=1);

namespace Tests\Support;

use Illuminate\Cache\ArrayStore;

final class RacingArrayStore extends ArrayStore
{
    public function __construct(
        private readonly string $needle,
        private readonly int $concurrent,
    ) {
        parent::__construct();
    }

    /**
     * @param  string  $key
     */
    public function increment($key, $value = 1): int
    {
        $extra = str_contains($key, $this->needle) && ! str_ends_with($key, ':timer') ? $this->concurrent : 0;

        return (int) parent::increment($key, (is_int($value) ? $value : 1) + $extra);
    }
}
