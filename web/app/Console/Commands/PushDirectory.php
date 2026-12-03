<?php

declare(strict_types=1);

namespace App\Console\Commands;

use App\Social\Directory;
use Illuminate\Console\Command;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Log;

final class PushDirectory extends Command
{
    public const MAX_ROUNDS = 50;

    protected $signature = 'doxland:directory-sync {--all : push every account again, not only the changed ones}';

    protected $description = 'Push usernames, join dates and ban state of changed accounts into core\'s user directory';

    public function handle(Directory $directory): int
    {
        if ($this->option('all') === true) {
            $marked = DB::update('UPDATE users SET directory_version = directory_version + 1');
            $this->line('marked '.$marked.' account(s) for a full push');
        }
        $pushed = 0;
        $failed = 0;
        for ($round = 0; $round < self::MAX_ROUNDS; $round++) {
            $result = $directory->pushPending(Directory::BATCH);
            $pushed += $result->pushed;
            $failed += $result->failed;
            if (! $result->more || $result->failed > 0) {
                break;
            }
        }
        Log::info('directory pushed', ['event' => 'directory_sync', 'pushed' => $pushed, 'failed' => $failed]);
        $this->info('pushed '.$pushed.' account(s)'.($failed > 0 ? ', '.$failed.' failed and stay pending' : ''));

        return $failed > 0 ? self::FAILURE : self::SUCCESS;
    }
}
