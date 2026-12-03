<?php

declare(strict_types=1);

namespace App\Telegram\Data;

use App\Support\Internal\Reader;
use Carbon\CarbonImmutable;

final readonly class TgLinkPending
{
    public function __construct(
        public CarbonImmutable $expiresAt,
        public int $secondsLeft,
    ) {}

    public static function from(Reader $r): self
    {
        $r->require(['expires_at', 'seconds_left']);

        return new self($r->time('expires_at'), $r->int('seconds_left', 0, TgLinkToken::TTL));
    }
}
