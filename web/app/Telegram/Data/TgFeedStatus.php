<?php

declare(strict_types=1);

namespace App\Telegram\Data;

use App\Support\Internal\Reader;

final readonly class TgFeedStatus
{
    public function __construct(
        public int $after,
        public ?int $lagSeconds,
    ) {}

    public static function from(Reader $r): self
    {
        $r->require(['after', 'lag_seconds']);

        return new self($r->int('after'), $r->nullableInt('lag_seconds'));
    }
}
