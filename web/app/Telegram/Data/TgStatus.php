<?php

declare(strict_types=1);

namespace App\Telegram\Data;

use App\Support\Internal\Reader;
use Carbon\CarbonImmutable;

final readonly class TgStatus
{
    /** @param 'polling'|'webhook' $mode */
    public function __construct(
        public string $mode,
        public ?CarbonImmutable $lastUpdateAt,
        public TgLanes $updatesPending,
        public TgScopes $opsPending,
        public TgChannelStatus $channel,
        public TgFeedStatus $feed,
        public TgSwitch $stars,
        public TgSwitch $announce,
    ) {}

    public static function from(Reader $r): self
    {
        $r->require(['mode', 'last_update_at', 'updates_pending', 'ops_pending', 'channel', 'feed', 'stars', 'announce']);

        return new self(
            $r->enum('mode', ['polling', 'webhook']),
            $r->nullableTime('last_update_at'),
            TgLanes::from($r->object('updates_pending')),
            TgScopes::from($r->object('ops_pending')),
            TgChannelStatus::from($r->object('channel')),
            TgFeedStatus::from($r->object('feed')),
            TgSwitch::from($r->object('stars')),
            TgSwitch::from($r->object('announce')),
        );
    }
}
