<?php

declare(strict_types=1);

namespace App\Support;

use App\Core\CoreUnavailable;
use Illuminate\Contracts\Redis\Factory as RedisFactory;
use Illuminate\Support\Facades\Log;
use InvalidArgumentException;
use Throwable;

final class Metrics
{
    public const KEY = 'metrics';

    public const MAX_FIELDS = 16384;

    public const MAX_SPILL_FIELDS = 128;

    public const MAX_PENDING_FIELDS = 512;

    public const INCREMENT_ALL = "for i = 1, #ARGV, 2 do redis.call('HINCRBY', KEYS[1], ARGV[i], ARGV[i + 1]) end return #ARGV / 2";

    public const COUNTERS = [
        'doxland_web_logins_total' => ['outcome'],
        'doxland_web_registrations_total' => ['result'],
        'doxland_web_core_calls_total' => ['status_class'],
        'doxland_web_core_refusals_total' => ['reason'],
        'doxland_web_core_breaker_transitions_total' => ['to'],
        'doxland_web_pay_calls_total' => ['status_class'],
        'doxland_web_pay_breaker_transitions_total' => ['to'],
        'doxland_web_tg_calls_total' => ['status_class'],
        'doxland_web_tg_breaker_transitions_total' => ['to'],
        'doxland_web_checkout_total' => ['method', 'result'],
        'doxland_web_csrf_failures_total' => [],
        'doxland_web_csrf_stateless_total' => ['result'],
        'doxland_web_twofactor_total' => ['outcome'],
        'doxland_web_page_cache_total' => ['route', 'result'],
        'doxland_web_form_tokens_total' => ['form', 'result'],
        'doxland_web_trace_spans_dropped_total' => [],
        'doxland_web_passkey_total' => ['ceremony', 'result'],
        'doxland_web_feed_total' => ['feed', 'status'],
        'doxland_web_embed_total' => ['status'],
        'doxland_web_bulk_total' => ['step', 'result'],
        'doxland_web_paste_views_total' => ['view'],
        'doxland_web_prefs_total' => ['kind'],
        'doxland_web_social_total' => ['action', 'result'],
        'doxland_web_keyd_errors_total' => ['reason'],
        'doxland_web_degraded_total' => ['part'],
        'doxland_web_compressed_total' => ['outcome'],
        'doxland_web_etag_total' => ['result'],
        'doxland_web_sessions_total' => ['result'],
        'doxland_web_proxy_total' => ['proxy', 'status_class'],
        'doxland_web_photos_total' => ['action', 'result'],
        'doxland_web_messages_total' => ['action', 'result'],
        'doxland_web_crews_total' => ['action', 'result'],
        'doxland_web_discover_total' => ['action', 'result'],
        'doxland_web_metrics_spilled_total' => ['result'],
        'doxland_keys_rewrap_total' => ['service', 'result'],
        'doxland_web_nav_total' => ['purpose', 'outcome'],
        'doxland_web_friends_total' => ['action', 'result'],
        'doxland_web_groups_total' => ['action', 'result'],
        'doxland_web_block_cache_total' => ['block', 'result'],
        'doxland_web_gateway_total' => ['outcome'],
        'doxland_api_requests_total' => ['owner', 'operation', 'principal', 'status_class'],
        'doxland_api_idempotency_total' => ['owner', 'result'],
        'doxland_api_deprecated_total' => ['operation'],
        'doxland_web_core_batches_total' => ['calls'],
    ];

    public const HISTOGRAMS = [
        'doxland_web_page_seconds' => ['route'],
        'doxland_web_core_call_seconds' => ['method'],
        'doxland_web_nav_seconds' => ['route'],
        'doxland_web_request_phase_seconds' => ['phase'],
        'doxland_api_request_seconds' => ['owner', 'operation'],
    ];

    public const BYTE_HISTOGRAMS = [
        'doxland_web_nav_bytes' => ['route'],
    ];

    public const BUCKETS = ['0.005', '0.01', '0.025', '0.05', '0.1', '0.25', '0.5', '1', '2.5', '5', '10'];

    public const BYTE_BUCKETS = ['1024', '4096', '16384', '65536', '262144', '1048576', '2097152'];

    public const MAX_OBSERVED_BYTES = 67_108_864;

    public const DEGRADED_PARTS = ['valkey', 'core', 'keyd', 'pay', 'tg', 'database', 'scanner', 'state_file', 'otlp', 'catalog', 'view'];

    private const LABEL_VALUE = '/\A[a-z0-9_.]{1,48}\z/';

    private const FIELD = '/\Adoxland_(?:web|keys|api)_[a-z0-9_]+(\{[a-z_]+="[a-z0-9_.]{1,48}"(,[a-z_]+="[a-z0-9_.]{1,48}")*\})?\z/';

    private bool $deferred = false;

    /** @var array<string, int> */
    private array $pending = [];

    public function __construct(
        private readonly RedisFactory $redis,
        private readonly ValkeyHealth $valkey,
        private readonly ?StateFile $spill = null,
    ) {}

    public function defer(): void
    {
        $this->deferred = true;
    }

    public function flush(): void
    {
        $this->deferred = false;
        $fields = $this->pending;
        $this->pending = [];
        if ($fields !== []) {
            $this->write($fields);
        }
    }

    /** @param array<string, string> $labels */
    public static function field(string $name, array $labels): string
    {
        $expected = self::COUNTERS[$name] ?? null;
        if ($expected === null || array_keys($labels) !== $expected) {
            throw new InvalidArgumentException('Unknown metric or labels.');
        }

        return self::sample($name, $labels);
    }

    /** @param array<string, string> $labels */
    public function increment(string $name, array $labels = [], int $by = 1): void
    {
        $field = self::field($name, $labels);
        if ($by < 1) {
            return;
        }
        $this->add([$field => min($by, 1_000_000)]);
    }

    /** @param array<string, string> $labels */
    public function observe(string $name, array $labels, float $seconds): void
    {
        $expected = self::HISTOGRAMS[$name] ?? null;
        if ($expected === null || array_keys($labels) !== $expected || ! is_finite($seconds)) {
            throw new InvalidArgumentException('Unknown histogram or labels.');
        }
        $seconds = max(0.0, $seconds);
        $bucket = '+Inf';
        foreach (self::BUCKETS as $bound) {
            if ($seconds <= (float) $bound) {
                $bucket = $bound;

                break;
            }
        }
        $this->add([
            self::sample($name.'_bucket', $labels + ['le' => $bucket === '+Inf' ? 'inf' : $bucket]) => 1,
            self::sample($name.'_count', $labels) => 1,
            self::sample($name.'_sum_us', $labels) => (int) min(3_600_000_000, round($seconds * 1_000_000)),
        ]);
    }

    /** @param array<string, string> $labels */
    public function observeBytes(string $name, array $labels, int $bytes): void
    {
        $expected = self::BYTE_HISTOGRAMS[$name] ?? null;
        if ($expected === null || array_keys($labels) !== $expected) {
            throw new InvalidArgumentException('Unknown byte histogram or labels.');
        }
        $bytes = max(0, min(self::MAX_OBSERVED_BYTES, $bytes));
        $bucket = 'inf';
        foreach (self::BYTE_BUCKETS as $bound) {
            if ($bytes <= (int) $bound) {
                $bucket = $bound;

                break;
            }
        }
        $this->add([
            self::sample($name.'_bucket', $labels + ['le' => $bucket]) => 1,
            self::sample($name.'_count', $labels) => 1,
            self::sample($name.'_sum_bytes', $labels) => $bytes,
        ]);
    }

    public function degraded(string $part, string $operation, ?Throwable $cause = null): void
    {
        if (! in_array($part, self::DEGRADED_PARTS, true) || preg_match('/\A[a-z0-9_]{1,48}\z/', $operation) !== 1) {
            throw new InvalidArgumentException('Unknown degraded part or operation.');
        }
        Log::warning('degraded', [
            'event' => 'degraded',
            'part' => $part,
            'op' => $operation,
            'error_kind' => $cause === null ? null : $cause::class,
            'reason' => $cause instanceof CoreUnavailable ? $cause->reason : null,
            'field' => $cause instanceof CoreUnavailable ? $cause->field : null,
        ]);
        $this->increment('doxland_web_degraded_total', ['part' => $part]);
    }

    /** @param list<array{name: string, labels: array<string, string>, value: int}> $gauges */
    public function render(array $gauges = []): string
    {
        $counts = $this->counts();
        foreach ($this->spilled() as $field => $value) {
            if ($counts !== null) {
                $counts[$field] = ($counts[$field] ?? 0) + $value;
            }
        }
        $lines = [];
        foreach (self::COUNTERS as $name => $labels) {
            $lines[] = '# TYPE '.$name.' counter';
            if ($counts === null) {
                continue;
            }
            $found = false;
            foreach ($counts as $field => $value) {
                if ($field === $name || str_starts_with($field, $name.'{')) {
                    $lines[] = $field.' '.$value;
                    $found = true;
                }
            }
            if (! $found && $labels === []) {
                $lines[] = $name.' 0';
            }
        }
        foreach (array_keys(self::HISTOGRAMS) as $name) {
            $lines[] = '# TYPE '.$name.' histogram';
            foreach (self::histogram($name, $counts ?? [], self::BUCKETS, false) as $line) {
                $lines[] = $line;
            }
        }
        foreach (array_keys(self::BYTE_HISTOGRAMS) as $name) {
            $lines[] = '# TYPE '.$name.' histogram';
            foreach (self::histogram($name, $counts ?? [], self::BYTE_BUCKETS, true) as $line) {
                $lines[] = $line;
            }
        }
        $typed = [];
        foreach ($gauges as $gauge) {
            if (preg_match('/\Adoxland_(?:web|keys|api)_[a-z0-9_]{1,64}\z/', $gauge['name']) !== 1) {
                throw new InvalidArgumentException('Invalid gauge name.');
            }
            if (! isset($typed[$gauge['name']])) {
                $typed[$gauge['name']] = true;
                $lines[] = '# TYPE '.$gauge['name'].' gauge';
            }
            $lines[] = self::sample($gauge['name'], $gauge['labels']).' '.$gauge['value'];
        }

        return implode("\n", $lines)."\n";
    }

    /**
     * @param  array<string, int>  $counts
     * @param  list<string>  $bounds
     * @return list<string>
     */
    private static function histogram(string $name, array $counts, array $bounds, bool $bytes): array
    {
        $series = [];
        $prefix = $name.'_bucket{';
        foreach ($counts as $field => $value) {
            if (! str_starts_with($field, $prefix) || preg_match('/\A(.*?),?le="([0-9.]+|inf)"\}\z/', mb_substr($field, mb_strlen($prefix)), $match) !== 1) {
                continue;
            }
            $series[$match[1]][$match[2]] = $value;
        }
        ksort($series, SORT_STRING);
        $lines = [];
        foreach ($series as $labels => $buckets) {
            $selector = $labels === '' ? '' : $labels.',';
            $running = 0;
            foreach ([...$bounds, 'inf'] as $bound) {
                $running += $buckets[$bound] ?? 0;
                $lines[] = $name.'_bucket{'.$selector.'le="'.($bound === 'inf' ? '+Inf' : $bound).'"} '.$running;
            }
            $suffix = $labels === '' ? '' : '{'.$labels.'}';
            $lines[] = $name.'_sum'.$suffix.' '.($bytes
                ? (string) ($counts[$name.'_sum_bytes'.$suffix] ?? 0)
                : sprintf('%.6F', ($counts[$name.'_sum_us'.$suffix] ?? 0) / 1_000_000));
            $lines[] = $name.'_count'.$suffix.' '.($counts[$name.'_count'.$suffix] ?? $running);
        }

        return $lines;
    }

    /** @param array<string, int> $fields */
    private function add(array $fields): void
    {
        if (! $this->deferred) {
            $this->write($fields);

            return;
        }
        foreach ($fields as $field => $value) {
            $this->pending[$field] = min(PHP_INT_MAX - $value, $this->pending[$field] ?? 0) + $value;
        }
        if (count($this->pending) >= self::MAX_PENDING_FIELDS) {
            $fields = $this->pending;
            $this->pending = [];
            $this->write($fields);
        }
    }

    /** @param array<string, int> $fields */
    private function write(array $fields): void
    {
        if (! $this->valkey->available()) {
            $this->toSpill($fields);

            return;
        }
        $pending = $this->takeSpill();
        foreach ($pending as $field => $value) {
            $fields[$field] = ($fields[$field] ?? 0) + $value;
        }
        try {
            $connection = $this->redis->connection();
            if (count($fields) === 1) {
                $connection->command('hincrby', [self::KEY, array_key_first($fields), reset($fields)]);

                return;
            }
            $arguments = [];
            foreach ($fields as $field => $value) {
                $arguments[] = $field;
                $arguments[] = $value;
            }
            $connection->command('eval', [self::INCREMENT_ALL, 1, self::KEY, ...$arguments]);
        } catch (Throwable $exception) {
            $this->valkey->failed($exception);
            $this->toSpill($fields);
        }
    }

    /** @param array<string, int> $fields */
    private function toSpill(array $fields): void
    {
        if ($this->spill !== null) {
            self::spillInto($this->spill, $fields);
        }
    }

    /** @param array<string, int> $fields */
    public static function spillInto(StateFile $spill, array $fields): void
    {
        foreach (array_keys($fields) as $field) {
            if (preg_match(self::FIELD, $field) !== 1) {
                throw new InvalidArgumentException('Invalid metric field.');
            }
        }
        try {
            $spill->update(static function (array $state) use ($fields): array {
                $counts = is_array($state['counts'] ?? null) ? $state['counts'] : [];
                $dropped = is_int($state['dropped'] ?? null) ? $state['dropped'] : 0;
                foreach ($fields as $field => $value) {
                    if (array_key_exists($field, $counts) || count($counts) < self::MAX_SPILL_FIELDS) {
                        $current = $counts[$field] ?? 0;
                        $counts[$field] = min(PHP_INT_MAX - $value, is_int($current) ? $current : 0) + $value;
                    } else {
                        $dropped++;
                    }
                }

                return [['counts' => $counts, 'dropped' => $dropped], null];
            });
        } catch (StateFileUnavailable) {
            return;
        }
    }

    /** @return array<string, int> */
    private function takeSpill(): array
    {
        if ($this->spill === null || ! is_file($this->spill->path())) {
            return [];
        }
        try {
            $taken = $this->spill->update(static fn (array $state): array => [['counts' => [], 'dropped' => 0], $state]);
        } catch (StateFileUnavailable) {
            return [];
        }
        $out = self::validSpill($taken);
        $dropped = $taken['dropped'] ?? 0;
        if (is_int($dropped) && $dropped > 0) {
            $out[self::field('doxland_web_metrics_spilled_total', ['result' => 'dropped'])] = $dropped;
        }
        if ($out !== []) {
            $out[self::field('doxland_web_metrics_spilled_total', ['result' => 'flushed'])] = count($out);
        }

        return $out;
    }

    /** @return array<string, int> */
    private function spilled(): array
    {
        return $this->spill === null ? [] : self::validSpill($this->spill->read());
    }

    /**
     * @param  array<string, mixed>  $state
     * @return array<string, int>
     */
    private static function validSpill(array $state): array
    {
        $out = [];
        $counts = $state['counts'] ?? null;
        foreach (is_array($counts) ? $counts : [] as $field => $value) {
            if (is_string($field) && preg_match(self::FIELD, $field) === 1 && is_int($value) && $value > 0 && count($out) < self::MAX_SPILL_FIELDS) {
                $out[$field] = $value;
            }
        }

        return $out;
    }

    /** @return array<string, int>|null */
    private function counts(): ?array
    {
        if (! $this->valkey->available()) {
            return null;
        }
        try {
            $values = $this->redis->connection()->command('hgetall', [self::KEY]);
        } catch (Throwable $exception) {
            $this->valkey->failed($exception);

            return null;
        }
        $counts = [];
        if (is_array($values)) {
            foreach ($values as $field => $value) {
                if (count($counts) >= self::MAX_FIELDS) {
                    break;
                }
                if (is_string($field) && preg_match(self::FIELD, $field) === 1
                    && (is_int($value) || (is_string($value) && ctype_digit($value)))) {
                    $counts[$field] = (int) $value;
                }
            }
        }
        ksort($counts, SORT_STRING);

        return $counts;
    }

    /** @param array<string, string> $labels */
    private static function sample(string $name, array $labels): string
    {
        $parts = [];
        foreach ($labels as $label => $value) {
            if (preg_match('/\A[a-z_]{1,32}\z/', $label) !== 1 || preg_match(self::LABEL_VALUE, $value) !== 1) {
                throw new InvalidArgumentException('Invalid metric label value.');
            }
            $parts[] = $label.'="'.$value.'"';
        }

        return $parts === [] ? $name : $name.'{'.implode(',', $parts).'}';
    }
}
