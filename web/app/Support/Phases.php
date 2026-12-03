<?php

declare(strict_types=1);

namespace App\Support;

use Closure;
use InvalidArgumentException;

final class Phases
{
    public const NAMES = ['core', 'valkey', 'keyd', 'db', 'view'];

    public const MAX_SECONDS = 3600.0;

    /** @var array<string, float> */
    private array $seconds = [];

    /** @var array<string, int> */
    private array $depth = [];

    public function add(string $phase, float $seconds): void
    {
        if (! in_array($phase, self::NAMES, true)) {
            throw new InvalidArgumentException('Unknown request phase.');
        }
        if (! is_finite($seconds) || $seconds <= 0.0 || ($this->depth[$phase] ?? 0) > 0) {
            return;
        }
        $this->seconds[$phase] = min(self::MAX_SECONDS, ($this->seconds[$phase] ?? 0.0) + $seconds);
    }

    /**
     * @template T
     *
     * @param  Closure(): T  $work
     * @return T
     */
    public function measure(string $phase, Closure $work): mixed
    {
        if (! in_array($phase, self::NAMES, true)) {
            throw new InvalidArgumentException('Unknown request phase.');
        }
        $outer = ($this->depth[$phase] ?? 0) === 0;
        $this->depth[$phase] = ($this->depth[$phase] ?? 0) + 1;
        $started = Clock::now();
        try {
            return $work();
        } finally {
            $this->depth[$phase]--;
            if ($outer) {
                $this->add($phase, Clock::now() - $started);
            }
        }
    }

    /** @return array<string, float> */
    public function seconds(): array
    {
        $out = [];
        foreach (self::NAMES as $phase) {
            if (isset($this->seconds[$phase])) {
                $out[$phase] = $this->seconds[$phase];
            }
        }

        return $out;
    }

    /** @return array<string, int> */
    public function milliseconds(): array
    {
        $out = [];
        foreach (self::NAMES as $phase) {
            $out[$phase.'_ms'] = (int) round(($this->seconds[$phase] ?? 0.0) * 1000);
        }

        return $out;
    }
}
