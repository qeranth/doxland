<?php

declare(strict_types=1);

namespace App\Core;

use App\Support\ValkeyHealth;
use Illuminate\Contracts\Cache\Repository as Cache;
use Throwable;

final class SiteStats
{
    public const CACHE_KEY = 'footer-stats';

    public const MAX_COUNT = 1_000_000_000_000;

    private const TTL = 60;

    private const FAILURE_TTL = 15;

    public function __construct(
        private readonly CoreClient $core,
        private readonly Cache $cache,
        private readonly ValkeyHealth $valkey,
    ) {}

    /** @return array{active: int, today: int}|null */
    public function footer(Actor $actor): ?array
    {
        if (! $this->valkey->available()) {
            return null;
        }
        try {
            $cached = $this->cache->get(self::CACHE_KEY);
        } catch (Throwable $exception) {
            $this->valkey->failed($exception);

            return null;
        }
        if (is_array($cached)) {
            return self::counts($cached['active'] ?? null, $cached['today'] ?? null);
        }

        $stats = null;
        try {
            $response = $this->core->get('/stats', [], $actor);
            $stats = $response->ok() ? self::counts($response->json['active_pastes'] ?? null, $response->json['pastes_last_24h'] ?? null) : null;
        } catch (CoreUnavailable) {
            $stats = null;
        }

        try {
            $this->cache->put(self::CACHE_KEY, $stats ?? [], $stats === null ? self::FAILURE_TTL : self::TTL);
        } catch (Throwable $exception) {
            $this->valkey->failed($exception);
        }

        return $stats;
    }

    /** @return array{active: int, today: int}|null */
    private static function counts(mixed $active, mixed $today): ?array
    {
        if (! is_int($active) || ! is_int($today) || $active < 0 || $today < 0 || $active > self::MAX_COUNT || $today > self::MAX_COUNT) {
            return null;
        }

        return ['active' => $active, 'today' => $today];
    }
}
