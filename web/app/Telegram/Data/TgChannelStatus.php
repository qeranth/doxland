<?php

declare(strict_types=1);

namespace App\Telegram\Data;

use App\Support\Internal\Reader;
use Carbon\CarbonImmutable;

final readonly class TgChannelStatus
{
    public function __construct(
        public ?int $id,
        public bool $rightsOk,
        public ?CarbonImmutable $pausedUntil,
        public ?CarbonImmutable $lastPostAt,
        public int $queued,
    ) {}

    public static function from(Reader $r): self
    {
        $r->require(['id', 'rights_ok', 'paused_until', 'last_post_at', 'queued']);

        return new self(
            $r->nullableInt('id', PHP_INT_MIN),
            $r->bool('rights_ok'),
            $r->nullableTime('paused_until'),
            $r->nullableTime('last_post_at'),
            $r->int('queued'),
        );
    }
}
