<?php

declare(strict_types=1);

namespace App\Support\Tracing;

use App\Support\Metrics;
use App\Support\ValkeyHealth;
use Illuminate\Contracts\Redis\Factory as RedisFactory;
use JsonException;
use Throwable;

final readonly class SpanQueue
{
    public const KEY = 'trace:spans';

    public const CAPACITY = 2048;

    public const BATCH = 512;

    private const HEX32 = '/\A[0-9a-f]{32}\z/';

    private const HEX16 = '/\A[0-9a-f]{16}\z/';

    public function __construct(
        private RedisFactory $redis,
        private ValkeyHealth $valkey,
        private Metrics $metrics,
    ) {}

    /** @param list<array{trace_id: string, span_id: string, parent_span_id: string|null, name: string, kind: int, start: float, end: float, attributes: array<string, string|int>, error: bool}> $spans */
    public function push(array $spans, int $dropped = 0): void
    {
        if ($spans !== [] && ! $this->valkey->available()) {
            $dropped += count($spans);
            $spans = [];
        }
        $encoded = [];
        foreach (array_slice($spans, 0, self::BATCH) as $span) {
            try {
                $encoded[] = json_encode($span, JSON_UNESCAPED_SLASHES | JSON_PRESERVE_ZERO_FRACTION | JSON_THROW_ON_ERROR);
            } catch (JsonException) {
                $dropped++;
            }
        }
        $dropped += max(0, count($spans) - self::BATCH);
        if ($encoded !== []) {
            try {
                $connection = $this->redis->connection();
                $length = $connection->command('rpush', [self::KEY, ...$encoded]);
                if (is_int($length) && $length > self::CAPACITY) {
                    $connection->command('ltrim', [self::KEY, -self::CAPACITY, -1]);
                    $dropped += $length - self::CAPACITY;
                }
            } catch (Throwable $exception) {
                $this->valkey->failed($exception);
                $dropped += count($encoded);
            }
        }
        if ($dropped > 0) {
            $this->metrics->increment('doxland_web_trace_spans_dropped_total', [], $dropped);
        }
    }

    /** @return list<array{trace_id: string, span_id: string, parent_span_id: string|null, name: string, kind: int, start: float, end: float, attributes: array<string, string|int>, error: bool}> */
    public function pop(int $max = self::BATCH): array
    {
        $max = max(1, min(self::BATCH, $max));
        if (! $this->valkey->available()) {
            return [];
        }
        try {
            $raw = $this->redis->connection()->command('lpop', [self::KEY, $max]);
        } catch (Throwable $exception) {
            $this->valkey->failed($exception);

            return [];
        }
        $spans = [];
        foreach (is_array($raw) ? $raw : [] as $item) {
            $span = is_string($item) ? self::decode($item) : null;
            if ($span !== null) {
                $spans[] = $span;
            }
        }

        return $spans;
    }

    /** @return array{trace_id: string, span_id: string, parent_span_id: string|null, name: string, kind: int, start: float, end: float, attributes: array<string, string|int>, error: bool}|null */
    public static function decode(string $item): ?array
    {
        if (mb_strlen($item, '8bit') > 8192) {
            return null;
        }
        try {
            $data = json_decode($item, true, 4, JSON_THROW_ON_ERROR);
        } catch (JsonException) {
            return null;
        }
        if (! is_array($data)) {
            return null;
        }
        $trace = $data['trace_id'] ?? null;
        $span = $data['span_id'] ?? null;
        $parent = $data['parent_span_id'] ?? null;
        $name = $data['name'] ?? null;
        $kind = $data['kind'] ?? null;
        $start = $data['start'] ?? null;
        $end = $data['end'] ?? null;
        $attributes = $data['attributes'] ?? null;
        $error = $data['error'] ?? null;
        if (! is_string($trace) || preg_match(self::HEX32, $trace) !== 1
            || ! is_string($span) || preg_match(self::HEX16, $span) !== 1
            || ($parent !== null && (! is_string($parent) || preg_match(self::HEX16, $parent) !== 1))
            || ! is_string($name) || $name === '' || mb_strlen($name) > 96
            || ($kind !== Spans::SERVER && $kind !== Spans::CLIENT)
            || ! (is_float($start) || is_int($start)) || ! (is_float($end) || is_int($end)) || $start < 0 || $end < $start
            || ! is_array($attributes) || ! is_bool($error)) {
            return null;
        }
        $kept = [];
        foreach ($attributes as $key => $value) {
            if (is_string($key) && in_array($key, Spans::ATTRIBUTES, true) && (is_int($value) || (is_string($value) && mb_strlen($value) <= 128))) {
                $kept[$key] = $value;
            }
        }

        return [
            'trace_id' => $trace,
            'span_id' => $span,
            'parent_span_id' => $parent,
            'name' => $name,
            'kind' => $kind,
            'start' => (float) $start,
            'end' => (float) $end,
            'attributes' => $kept,
            'error' => $error,
        ];
    }
}
