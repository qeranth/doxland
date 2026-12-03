<?php

declare(strict_types=1);

namespace App\Telegram\Data;

use App\Support\Internal\Reader;
use Carbon\CarbonImmutable;

final readonly class TgLinkToken
{
    public const TTL = 600;

    public function __construct(
        public string $deepLink,
        public CarbonImmutable $expiresAt,
        public int $secondsLeft,
    ) {}

    public static function from(Reader $r, string $botUsername): self
    {
        $r->require(['deep_link', 'expires_at', 'seconds_left']);
        $link = $r->string('deep_link', '#\Ahttps://t\.me/[A-Za-z0-9_]{5,32}\?start=lk_[A-Za-z0-9_-]{43}\z#', 120);
        $bot = mb_substr($link, mb_strlen('https://t.me/'), (int) mb_strpos($link, '?') - mb_strlen('https://t.me/'));
        if (mb_strtolower($bot) !== mb_strtolower($botUsername)) {
            $r->fail('deep_link');
        }

        return new self($link, $r->time('expires_at'), $r->int('seconds_left', 1, self::TTL));
    }
}
