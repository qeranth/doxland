<?php

declare(strict_types=1);

namespace App\Console\Commands;

use Illuminate\Console\Command;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Log;

final class PruneAuthData extends Command
{
    public const BATCH = 5000;

    public const MAX_BATCHES = 200;

    private const ATTEMPTS = <<<'SQL'
        DELETE FROM login_attempts
        WHERE id IN (
            SELECT id FROM login_attempts
            WHERE created_at < now() - interval '7 days'
            ORDER BY id
            LIMIT ?
        )
        SQL;

    private const SESSIONS = <<<'SQL'
        DELETE FROM user_sessions
        WHERE id IN (
            SELECT id FROM user_sessions
            WHERE last_seen_at < now() - interval '7 days'
               OR (revoked_at IS NOT NULL AND revoked_at < now() - interval '7 days')
            ORDER BY id
            LIMIT ?
        )
        SQL;

    protected $signature = 'doxland:prune-auth {--batch=5000 : rows deleted per statement (100 to 5000)}';

    protected $description = 'Delete login attempts and session registry rows older than 7 days, in bounded batches';

    public function handle(): int
    {
        $batch = $this->option('batch');
        if (! is_string($batch) || preg_match('/\A[1-9][0-9]{2,3}\z/', $batch) !== 1 || (int) $batch > self::BATCH) {
            $this->error('--batch must be a whole number from 100 to '.self::BATCH);

            return self::INVALID;
        }
        [$attempts, $attemptsDone] = $this->prune(self::ATTEMPTS, (int) $batch);
        [$sessions, $sessionsDone] = $this->prune(self::SESSIONS, (int) $batch);
        $complete = $attemptsDone && $sessionsDone;
        Log::info('auth data pruned', ['event' => 'prune_auth', 'outcome' => $complete ? 'complete' : 'partial']);
        $this->info('pruned '.$attempts.' login attempts and '.$sessions.' sessions'.($complete ? '' : '; more rows remain for the next run'));

        return self::SUCCESS;
    }

    /** @return array{0: int, 1: bool} */
    private function prune(string $statement, int $batch): array
    {
        $total = 0;
        for ($round = 0; $round < self::MAX_BATCHES; $round++) {
            $deleted = DB::delete($statement, [$batch]);
            $total += $deleted;
            if ($deleted < $batch) {
                return [$total, true];
            }
        }

        return [$total, false];
    }
}
