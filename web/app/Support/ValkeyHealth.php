<?php

declare(strict_types=1);

namespace App\Support;

use Illuminate\Contracts\Redis\Factory as RedisFactory;
use Illuminate\Support\Facades\Log;
use Throwable;

final class ValkeyHealth
{
    public const DOWN_SECONDS = 2.0;

    public const PING_INTERVAL = 1.0;

    private ?bool $up = null;

    public function __construct(
        private readonly StateFile $file,
        private readonly RedisFactory $redis,
        private readonly ?StateFile $spill = null,
    ) {}

    public function available(): bool
    {
        if ($this->up !== null) {
            return $this->up;
        }
        $now = Clock::now();
        if (self::downUntil($this->file->read(), $now) <= $now) {
            return $this->up = true;
        }
        try {
            $probe = $this->file->update(static function (array $state) use ($now): array {
                $last = self::float($state['last_ping'] ?? null);
                if (self::downUntil($state, $now) <= $now) {
                    return [null, 'up'];
                }
                if ($now - $last < self::PING_INTERVAL && $now >= $last) {
                    return [null, 'down'];
                }
                $state['last_ping'] = $now;

                return [$state, 'probe'];
            });
        } catch (StateFileUnavailable) {
            $probe = 'probe';
        }
        if ($probe !== 'probe') {
            return $this->up = $probe === 'up';
        }
        try {
            $this->redis->connection()->command('ping');
        } catch (Throwable $exception) {
            $this->failed($exception);

            return false;
        }
        try {
            $this->file->update(static fn (array $state): array => [['down_until' => 0.0, 'last_ping' => Clock::now()], null]);
        } catch (StateFileUnavailable) {
            return $this->up = true;
        }
        Log::info('valkey available', ['event' => 'valkey_up']);

        return $this->up = true;
    }

    public function failed(Throwable $exception): void
    {
        $this->up = false;
        $now = Clock::now();
        try {
            $this->file->update(static function (array $state) use ($now): array {
                $until = max(self::downUntil($state, $now), $now + self::DOWN_SECONDS);

                return [['down_until' => $until, 'last_ping' => $now], null];
            });
        } catch (StateFileUnavailable) {
            return;
        } finally {
            Log::warning('valkey unavailable', ['event' => 'valkey_down', 'part' => 'valkey', 'error_kind' => $exception::class]);
            if ($this->spill !== null) {
                Metrics::spillInto($this->spill, [Metrics::field('doxland_web_degraded_total', ['part' => 'valkey']) => 1]);
            }
        }
    }

    public function isUp(): bool
    {
        $now = Clock::now();

        return self::downUntil($this->file->read(), $now) <= $now;
    }

    /** @param array<string, mixed> $state */
    private static function downUntil(array $state, float $now): float
    {
        $until = self::float($state['down_until'] ?? null);

        return $until > $now + self::DOWN_SECONDS + 1.0 ? 0.0 : $until;
    }

    private static function float(mixed $value): float
    {
        return (is_float($value) || is_int($value)) && is_finite((float) $value) && $value >= 0 ? (float) $value : 0.0;
    }
}
