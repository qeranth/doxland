<?php

declare(strict_types=1);

namespace App\Support\Internal;

use App\Support\Clock;
use App\Support\Metrics;
use App\Support\StateFile;
use App\Support\StateFileUnavailable;
use Illuminate\Support\Facades\Log;
use InvalidArgumentException;

final class CircuitBreaker
{
    public const SERVICES = ['core', 'pay', 'tg'];

    public const CLOSED = 'closed';

    public const OPEN = 'open';

    public const HALF_OPEN = 'half_open';

    public const STATES = [self::CLOSED, self::OPEN, self::HALF_OPEN];

    public const WINDOW_SECONDS = 10;

    public const MIN_CALLS = 20;

    public const OPEN_SECONDS = 15;

    public const MAX_OPEN_SECONDS = 60;

    public const PROBE_INTERVAL = 2.0;

    public const CLOSE_AFTER = 3;

    private bool $warned = false;

    public function __construct(
        private readonly StateFile $file,
        private readonly Metrics $metrics,
        public readonly string $service = 'core',
    ) {
        if (! in_array($service, self::SERVICES, true)) {
            throw new InvalidArgumentException('Unknown breaker service.');
        }
    }

    public function admit(): int
    {
        $now = Clock::now();
        try {
            [$retryAfter, $transition] = $this->file->update(static function (array $raw) use ($now): array {
                $state = self::normalise($raw);
                if ($state['state'] === self::CLOSED) {
                    return [null, [0, null]];
                }
                if ($state['state'] === self::OPEN) {
                    if ($state['opened_at'] > $now) {
                        $state['opened_at'] = $now;

                        return [$state, [self::seconds($state['open_for']), null]];
                    }
                    $until = $state['opened_at'] + $state['open_for'];
                    if ($now < $until) {
                        return [null, [self::seconds($until - $now), null]];
                    }
                    $state['state'] = self::HALF_OPEN;
                    $state['probe_at'] = $now;
                    $state['successes'] = 0;

                    return [$state, [0, self::HALF_OPEN]];
                }
                $since = $now - $state['probe_at'];
                if ($since >= self::PROBE_INTERVAL || $since < 0) {
                    $state['probe_at'] = $now;

                    return [$state, [0, null]];
                }

                return [null, [self::seconds(self::PROBE_INTERVAL - $since), null]];
            });
        } catch (StateFileUnavailable $exception) {
            $this->unavailable($exception);

            return 0;
        }
        $this->transitioned($transition);

        return $retryAfter;
    }

    public function record(bool $success): void
    {
        $now = Clock::now();
        try {
            $transition = $this->file->update(static function (array $raw) use ($now, $success): array {
                $state = self::normalise($raw);
                if ($state['state'] === self::OPEN) {
                    return [null, null];
                }
                if ($state['state'] === self::HALF_OPEN) {
                    if (! $success) {
                        $state['state'] = self::OPEN;
                        $state['opened_at'] = $now;
                        $state['open_for'] = min(self::MAX_OPEN_SECONDS, $state['open_for'] * 2);
                        $state['successes'] = 0;

                        return [$state, self::OPEN];
                    }
                    $state['successes']++;
                    if ($state['successes'] < self::CLOSE_AFTER) {
                        return [$state, null];
                    }

                    return [self::closed(), self::CLOSED];
                }
                $second = (int) floor($now);
                $buckets = [];
                foreach ($state['buckets'] as $at => $counts) {
                    if ($at > $second - self::WINDOW_SECONDS && $at <= $second) {
                        $buckets[$at] = $counts;
                    }
                }
                [$calls, $failures] = $buckets[$second] ?? [0, 0];
                $buckets[$second] = [$calls + 1, $failures + ($success ? 0 : 1)];
                $totalCalls = 0;
                $totalFailures = 0;
                foreach ($buckets as [$bucketCalls, $bucketFailures]) {
                    $totalCalls += $bucketCalls;
                    $totalFailures += $bucketFailures;
                }
                if ($totalCalls >= self::MIN_CALLS && $totalFailures * 2 >= $totalCalls) {
                    return [[
                        'state' => self::OPEN,
                        'buckets' => [],
                        'opened_at' => $now,
                        'open_for' => self::OPEN_SECONDS,
                        'probe_at' => 0.0,
                        'successes' => 0,
                    ], self::OPEN];
                }
                $state['buckets'] = $buckets;

                return [$state, null];
            });
        } catch (StateFileUnavailable $exception) {
            $this->unavailable($exception);

            return;
        }
        $this->transitioned($transition);
    }

    public function state(): string
    {
        $state = self::normalise($this->file->read());
        if ($state['state'] === self::OPEN && Clock::now() >= $state['opened_at'] + $state['open_for']) {
            return self::HALF_OPEN;
        }

        return $state['state'];
    }

    /**
     * @param  array<string, mixed>  $raw
     * @return array{state: string, buckets: array<int, array{0: int, 1: int}>, opened_at: float, open_for: int, probe_at: float, successes: int}
     */
    public static function normalise(array $raw): array
    {
        $state = $raw['state'] ?? null;
        $openedAt = $raw['opened_at'] ?? null;
        $openFor = $raw['open_for'] ?? null;
        $probeAt = $raw['probe_at'] ?? null;
        $successes = $raw['successes'] ?? null;
        if (! is_string($state) || ! in_array($state, self::STATES, true)
            || ! (is_float($openedAt) || is_int($openedAt)) || $openedAt < 0
            || ! is_int($openFor) || $openFor < self::OPEN_SECONDS || $openFor > self::MAX_OPEN_SECONDS
            || ! (is_float($probeAt) || is_int($probeAt)) || $probeAt < 0
            || ! is_int($successes) || $successes < 0 || $successes >= self::CLOSE_AFTER) {
            return self::closed();
        }

        return [
            'state' => $state,
            'buckets' => self::buckets($raw['buckets'] ?? null),
            'opened_at' => (float) $openedAt,
            'open_for' => $openFor,
            'probe_at' => (float) $probeAt,
            'successes' => $successes,
        ];
    }

    /** @return array{state: string, buckets: array<int, array{0: int, 1: int}>, opened_at: float, open_for: int, probe_at: float, successes: int} */
    private static function closed(): array
    {
        return ['state' => self::CLOSED, 'buckets' => [], 'opened_at' => 0.0, 'open_for' => self::OPEN_SECONDS, 'probe_at' => 0.0, 'successes' => 0];
    }

    /** @return array<int, array{0: int, 1: int}> */
    private static function buckets(mixed $raw): array
    {
        if (! is_array($raw) || count($raw) > self::WINDOW_SECONDS + 1) {
            return [];
        }
        $buckets = [];
        foreach ($raw as $at => $counts) {
            $second = is_int($at) ? $at : (ctype_digit($at) ? (int) $at : null);
            if ($second === null || ! is_array($counts) || ! array_is_list($counts) || count($counts) !== 2) {
                continue;
            }
            [$calls, $failures] = $counts;
            if (is_int($calls) && is_int($failures) && $calls >= 1 && $failures >= 0 && $failures <= $calls && $calls <= 1_000_000) {
                $buckets[$second] = [$calls, $failures];
            }
        }

        return $buckets;
    }

    private static function seconds(float $value): int
    {
        return max(1, (int) ceil($value));
    }

    private function transitioned(?string $to): void
    {
        if ($to === null) {
            return;
        }
        $this->metrics->increment('doxland_web_'.$this->service.'_breaker_transitions_total', ['to' => $to]);
        Log::warning($this->service.' breaker', ['event' => 'breaker_transition', 'outcome' => $to]);
    }

    private function unavailable(StateFileUnavailable $exception): void
    {
        if ($this->warned) {
            return;
        }
        $this->warned = true;
        Log::warning($this->service.' breaker state unavailable', ['kind' => 'state_file', 'code' => $exception->stage]);
    }
}
