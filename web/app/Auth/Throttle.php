<?php

declare(strict_types=1);

namespace App\Auth;

use Carbon\CarbonImmutable;
use Illuminate\Cache\RateLimiter;
use Illuminate\Contracts\Cache\Repository;
use InvalidArgumentException;

final readonly class Throttle
{
    public const LOCKS = ['login'];

    public const MAX_LOCK_SECONDS = 86_400;

    public function __construct(
        private RateLimiter $limiter,
        private Repository $cache,
    ) {}

    public function attempt(ThrottleRule $rule, string $subject): int
    {
        $key = $this->key($rule->value, $subject);
        if ($this->limiter->hit($key, $rule->decaySeconds()) > $rule->maxAttempts()) {
            return max(1, $this->limiter->availableIn($key));
        }

        return 0;
    }

    public function hit(ThrottleRule $rule, string $subject): int
    {
        return $this->limiter->hit($this->key($rule->value, $subject), $rule->decaySeconds());
    }

    public function release(ThrottleRule $rule, string $subject): void
    {
        if ($this->attempts($rule, $subject) > 0) {
            $this->limiter->decrement($this->key($rule->value, $subject), $rule->decaySeconds());
        }
    }

    public function attempts(ThrottleRule $rule, string $subject): int
    {
        $attempts = $this->limiter->attempts($this->key($rule->value, $subject));

        return is_int($attempts) || (is_string($attempts) && ctype_digit($attempts)) ? (int) $attempts : 0;
    }

    public function clear(ThrottleRule $rule, string $subject): void
    {
        $this->limiter->clear($this->key($rule->value, $subject));
    }

    public function lock(string $name, string $subject, int $seconds): void
    {
        if (! in_array($name, self::LOCKS, true) || $seconds < 1 || $seconds > self::MAX_LOCK_SECONDS) {
            throw new InvalidArgumentException('Unknown lock or a lock outside 1 s to 1 day.');
        }
        $this->cache->put($this->key('lock-'.$name, $subject), CarbonImmutable::now()->getTimestamp() + $seconds, $seconds);
    }

    public function lockedFor(string $name, string $subject): int
    {
        if (! in_array($name, self::LOCKS, true)) {
            throw new InvalidArgumentException('Unknown lock.');
        }
        $until = $this->cache->get($this->key('lock-'.$name, $subject));
        if (is_string($until) && ctype_digit($until) && mb_strlen($until, '8bit') <= 12) {
            $until = (int) $until;
        }

        return is_int($until) ? max(0, min(self::MAX_LOCK_SECONDS, $until - CarbonImmutable::now()->getTimestamp())) : 0;
    }

    private function key(string $bucket, string $subject): string
    {
        return 'doxland-throttle:'.$bucket.':'.hash('sha256', $subject);
    }
}
