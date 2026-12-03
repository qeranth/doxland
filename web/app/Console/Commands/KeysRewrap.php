<?php

declare(strict_types=1);

namespace App\Console\Commands;

use App\Keyd\Domain;
use App\Keyd\Keyd;
use App\Keyd\KeydUnavailable;
use App\Keyd\WrappedKey;
use App\Seal\ObjectKeys;
use App\Support\Clock;
use App\Support\Metrics;
use App\Support\StateFile;
use App\Support\StateFileUnavailable;
use Illuminate\Console\Command;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Log;

final class KeysRewrap extends Command
{
    public const BATCH = Keyd::MAX_BATCH;

    public const BUDGET_SECONDS = 30.0;

    public const FIRST_BACKOFF = 15;

    public const MAX_BACKOFF = 300;

    public const SERVICE = 'web';

    protected $signature = 'doxland:keys-rewrap {--force : run even while backing off}';

    protected $description = 'Re-wrap the web object keys under the current key generation and report how many still use each older one';

    public function handle(Keyd $keyd, Metrics $metrics): int
    {
        $state = new StateFile(config()->string('doxland.rewrap_state_file'));
        $now = Clock::now();
        $previous = $state->read();
        $waitUntil = is_float($previous['wait_until'] ?? null) || is_int($previous['wait_until'] ?? null) ? (float) $previous['wait_until'] : 0.0;
        if (! $this->option('force') && $waitUntil > $now && $waitUntil <= $now + self::MAX_BACKOFF + 1) {
            $metrics->increment('doxland_keys_rewrap_total', ['service' => self::SERVICE, 'result' => 'backing_off']);
            $this->line('backing off for '.(int) ceil($waitUntil - $now).' s');

            return self::SUCCESS;
        }
        try {
            $hello = $keyd->hello();
            if (! $hello->unsealed) {
                throw KeydUnavailable::sealed();
            }
            $current = $hello->currentGeneration;
            [$moved, $skipped, $failed] = self::rewrap($keyd, $current, $now + self::BUDGET_SECONDS);
            $usage = self::usage($current);
            foreach ($usage as $generation => $domains) {
                foreach ($domains as $domain => $rows) {
                    $keyd->reportUsage($generation, $domain, $rows);
                }
            }
        } catch (KeydUnavailable $failure) {
            $delay = $failure->reason === 'busy' || $failure->reason === 'limit'
                ? min(self::MAX_BACKOFF, max(self::FIRST_BACKOFF, 2 * (is_int($previous['delay'] ?? null) ? $previous['delay'] : 0)))
                : self::FIRST_BACKOFF;
            self::remember($state, ['wait_until' => $now + $delay, 'delay' => $delay, 'remaining' => $previous['remaining'] ?? []]);
            $metrics->increment('doxland_keys_rewrap_total', ['service' => self::SERVICE, 'result' => 'paused']);
            Log::warning('object keys not rewrapped', ['event' => 'keys_rewrap', 'reason' => $failure->reason, 'retry_in' => $delay]);
            $this->error('The key service is '.$failure->reason.'; nothing was rewrapped.');

            return self::FAILURE;
        }
        $remaining = [];
        foreach ($usage as $generation => $domains) {
            $remaining[(string) $generation] = array_sum($domains);
        }
        self::remember($state, ['wait_until' => 0.0, 'delay' => 0, 'remaining' => $remaining, 'current' => $current]);
        foreach (['rewrapped' => $moved, 'skipped' => $skipped, 'failed' => $failed] as $result => $count) {
            if ($count > 0) {
                $metrics->increment('doxland_keys_rewrap_total', ['service' => self::SERVICE, 'result' => $result], $count);
            }
        }
        $left = array_sum($remaining);
        Log::info('object keys rewrapped', ['event' => 'keys_rewrap', 'generation' => $current, 'rewrapped' => $moved, 'skipped' => $skipped, 'failed' => $failed, 'remaining' => $left]);
        $this->line('generation '.$current.': '.$moved.' rewrapped, '.$skipped.' skipped, '.$failed.' failed, '.$left.' left on older generations');

        return $failed > 0 ? self::FAILURE : self::SUCCESS;
    }

    /** @return list<array{name: string, labels: array<string, string>, value: int}> */
    public static function gauges(): array
    {
        $state = (new StateFile(config()->string('doxland.rewrap_state_file')))->read();
        $remaining = $state['remaining'] ?? null;
        if (! is_array($remaining)) {
            return [];
        }
        $rows = 0;
        foreach ($remaining as $generation => $count) {
            if (preg_match('/\A[1-9][0-9]{0,9}\z/', (string) $generation) === 1 && is_int($count) && $count >= 0) {
                $rows += $count;
            }
        }

        return [['name' => 'doxland_keys_rewrap_remaining', 'labels' => ['service' => self::SERVICE], 'value' => $rows]];
    }

    /** @return array{0: int, 1: int, 2: int} */
    private static function rewrap(Keyd $keyd, int $current, float $deadline): array
    {
        $moved = 0;
        $skipped = 0;
        $failed = 0;
        $after = [0, 0, ''];
        while (Clock::now() < $deadline) {
            $rows = DB::select(
                'SELECT gen, domain, ref, wrapped FROM object_keys WHERE gen < ? AND (gen, domain, ref) > (?, ?, ?) ORDER BY gen, domain, ref LIMIT ?',
                [$current, $after[0], $after[1], $after[2], self::BATCH],
            );
            if ($rows === []) {
                break;
            }
            $keys = [];
            foreach ($rows as $row) {
                $key = self::key($row);
                if ($key === null) {
                    $failed++;
                } else {
                    $keys[] = $key;
                }
                if (is_object($row) && is_int($row->gen ?? null) && is_int($row->domain ?? null) && is_string($row->ref ?? null)) {
                    $after = [$row->gen, $row->domain, $row->ref];
                }
            }
            $fresh = $keys === [] ? [] : $keyd->rewrap($keys);
            foreach ($keys as $index => $old) {
                $new = $fresh[$index] ?? null;
                if ($new === null || $new->domain !== $old->domain || $new->ref !== $old->ref || $new->generation() !== $current) {
                    $failed++;

                    continue;
                }
                $updated = DB::update(
                    'UPDATE object_keys SET wrapped = ?, gen = ? WHERE domain = ? AND ref = ? AND wrapped = ?',
                    [ObjectKeys::bytea($new->wrapped), $new->generation(), $old->domain, $old->ref, ObjectKeys::bytea($old->wrapped)],
                );
                $moved += $updated;
                $skipped += 1 - $updated;
            }
            if (count($rows) < self::BATCH) {
                break;
            }
        }

        return [$moved, $skipped, $failed];
    }

    private static function key(mixed $row): ?WrappedKey
    {
        if (! is_object($row)) {
            return null;
        }
        $domain = $row->domain ?? null;
        $ref = $row->ref ?? null;
        $wrapped = ObjectKeys::bytes($row->wrapped ?? null);
        if (! is_int($domain) || $domain < Domain::FIRST || $domain > Domain::LAST || ! is_string($ref) || preg_match(Domain::REF, $ref) !== 1
            || $wrapped === null || ! WrappedKey::wellFormed($wrapped) || WrappedKey::generationOf($wrapped) !== ($row->gen ?? null)) {
            return null;
        }

        return new WrappedKey($domain, $ref, $wrapped);
    }

    /** @return array<int, array<int, int>> */
    private static function usage(int $current): array
    {
        $usage = [];
        for ($generation = 1; $generation < $current; $generation++) {
            foreach (Domain::cases() as $domain) {
                $usage[$generation][$domain->value] = 0;
            }
        }
        foreach (DB::select('SELECT gen, domain, count(*) AS n FROM object_keys WHERE gen < ? GROUP BY gen, domain', [$current]) as $row) {
            $generation = is_object($row) ? ($row->gen ?? null) : null;
            $domain = is_object($row) ? ($row->domain ?? null) : null;
            $count = is_object($row) ? ($row->n ?? null) : null;
            if (is_int($generation) && $generation >= 1 && is_int($domain) && $domain >= Domain::FIRST && $domain <= Domain::LAST && is_int($count)) {
                $usage[$generation][$domain] = $count;
            }
        }
        ksort($usage);

        return $usage;
    }

    /** @param array<string, mixed> $next */
    private static function remember(StateFile $state, array $next): void
    {
        try {
            $state->update(static fn (array $current): array => [$next, null]);
        } catch (StateFileUnavailable) {
            Log::warning('rewrap state not saved', ['event' => 'keys_rewrap', 'reason' => 'state_file']);
        }
    }
}
