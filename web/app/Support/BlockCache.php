<?php

declare(strict_types=1);

namespace App\Support;

use App\Keyd\KeydUnavailable;
use App\Seal\EpochSeals;
use App\Seal\Purpose;
use Closure;
use Illuminate\Contracts\Cache\Repository as Cache;
use InvalidArgumentException;
use JsonException;
use Throwable;

final readonly class BlockCache
{
    public const BLOCKS = ['today' => 60, 'ranks' => 60, 'staff_notes' => 5];

    public const KEY = '/\A[a-z][a-z0-9_-]{0,31}\z/';

    public const MAX_BYTES = 262_144;

    public function __construct(
        private Cache $cache,
        private ValkeyHealth $valkey,
        private EpochSeals $seals,
        private Metrics $metrics,
    ) {}

    /**
     * @param  Closure(): array<string, mixed>  $load
     * @return array<string, mixed>
     */
    public function remember(string $block, string $key, Closure $load): array
    {
        $name = self::name($block, $key);
        $cached = $this->read($block, $name);
        if ($cached !== null) {
            $this->count($block, 'hit');

            return $cached;
        }
        $value = $load();
        $this->write($block, $name, $value);

        return $value;
    }

    public function forget(string $block, string $key): void
    {
        if (! $this->valkey->available()) {
            return;
        }
        try {
            $this->cache->forget(self::name($block, $key));
            $this->count($block, 'dropped');
        } catch (Throwable $exception) {
            $this->valkey->failed($exception);
        }
    }

    public static function name(string $block, string $key): string
    {
        if (! array_key_exists($block, self::BLOCKS) || preg_match(self::KEY, $key) !== 1) {
            throw new InvalidArgumentException('Unknown cached block.');
        }

        return 'block:'.$block.':'.$key;
    }

    /** @return array<string, mixed>|null */
    private function read(string $block, string $name): ?array
    {
        if (! $this->valkey->available()) {
            $this->count($block, 'bypass');

            return null;
        }
        try {
            $raw = $this->cache->get($name);
        } catch (Throwable $exception) {
            $this->valkey->failed($exception);
            $this->count($block, 'bypass');

            return null;
        }
        if ($raw === null) {
            $this->count($block, 'miss');

            return null;
        }
        try {
            $opened = $this->seals->open(Purpose::Cache, $name, $raw);
        } catch (KeydUnavailable $failure) {
            $this->metrics->degraded('keyd', 'block_cache', $failure);
            $this->count($block, 'bypass');

            return null;
        }
        if ($opened === null || mb_strlen($opened, '8bit') > self::MAX_BYTES) {
            $this->count($block, 'refused');

            return null;
        }
        try {
            $value = json_decode($opened, true, 64, JSON_THROW_ON_ERROR);
        } catch (JsonException) {
            $this->count($block, 'refused');

            return null;
        }
        if (! is_array($value) || ($value !== [] && array_is_list($value))) {
            $this->count($block, 'refused');

            return null;
        }
        $out = [];
        foreach ($value as $member => $item) {
            $out[(string) $member] = $item;
        }

        return $out;
    }

    /** @param array<string, mixed> $value */
    private function write(string $block, string $name, array $value): void
    {
        if (! $this->valkey->available()) {
            return;
        }
        try {
            $encoded = json_encode($value, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR);
        } catch (JsonException) {
            $this->count($block, 'refused');

            return;
        }
        if (mb_strlen($encoded, '8bit') > self::MAX_BYTES) {
            $this->count($block, 'refused');

            return;
        }
        try {
            $sealed = $this->seals->seal(Purpose::Cache, $name, $encoded);
        } catch (KeydUnavailable $failure) {
            $this->metrics->degraded('keyd', 'block_cache', $failure);

            return;
        }
        try {
            $this->cache->put($name, $sealed, self::BLOCKS[$block]);
            $this->count($block, 'stored');
        } catch (Throwable $exception) {
            $this->valkey->failed($exception);
        }
    }

    private function count(string $block, string $result): void
    {
        $this->metrics->increment('doxland_web_block_cache_total', ['block' => $block, 'result' => $result]);
    }
}
