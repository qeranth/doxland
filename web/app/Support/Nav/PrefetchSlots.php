<?php

declare(strict_types=1);

namespace App\Support\Nav;

use App\Core\IpAddress;
use App\Keyd\KeydUnavailable;
use App\Seal\Tags;
use App\Support\Metrics;
use App\Support\ValkeyHealth;
use Illuminate\Contracts\Redis\Factory as RedisFactory;
use InvalidArgumentException;
use Throwable;

final class PrefetchSlots
{
    public const LIMIT = 4;

    public const TTL = 10;

    public const PREFIX = 'navp:';

    public const ACQUIRE = "local n = redis.call('INCR', KEYS[1]) if n == 1 then redis.call('EXPIRE', KEYS[1], ARGV[2]) end "
        ."if n > tonumber(ARGV[1]) then redis.call('DECR', KEYS[1]) return 0 end return n";

    public const RELEASE = "local n = redis.call('DECR', KEYS[1]) if n <= 0 then redis.call('DEL', KEYS[1]) end return n";

    private ?string $held = null;

    public function __construct(
        private readonly RedisFactory $redis,
        private readonly ValkeyHealth $valkey,
        private readonly Tags $tags,
        private readonly Metrics $metrics,
    ) {}

    public function acquire(?string $ip): bool
    {
        if ($this->held !== null) {
            throw new InvalidArgumentException('A prefetch slot is already held for this request.');
        }
        if ($ip === null || ! IpAddress::isValid($ip) || ! $this->valkey->available()) {
            return false;
        }
        try {
            $key = self::PREFIX.$this->tags->throttleKey('navp', IpAddress::subject($ip));
        } catch (KeydUnavailable $failure) {
            $this->metrics->degraded('keyd', 'nav_prefetch', $failure);

            return false;
        }
        try {
            $taken = $this->redis->connection()->command('eval', [self::ACQUIRE, 1, $key, self::LIMIT, self::TTL]);
        } catch (Throwable $exception) {
            $this->valkey->failed($exception);

            return false;
        }
        if (! is_int($taken) || $taken < 1 || $taken > self::LIMIT) {
            return false;
        }
        $this->held = $key;

        return true;
    }

    public function release(): void
    {
        $key = $this->held;
        $this->held = null;
        if ($key === null) {
            return;
        }
        try {
            $this->redis->connection()->command('eval', [self::RELEASE, 1, $key]);
        } catch (Throwable $exception) {
            $this->valkey->failed($exception);
        }
    }
}
