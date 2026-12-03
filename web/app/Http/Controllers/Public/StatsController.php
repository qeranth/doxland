<?php

declare(strict_types=1);

namespace App\Http\Controllers\Public;

use App\Core\Actor;
use App\Core\CoreClient;
use App\Core\CoreFailure;
use App\Core\Data\PublicStats;
use App\Http\Controllers\Controller;
use App\Support\ValkeyHealth;
use Illuminate\Contracts\Cache\Repository as Cache;
use Illuminate\Http\Request;
use Illuminate\Http\Response;
use Illuminate\Support\Facades\DB;
use Throwable;

final class StatsController extends Controller
{
    public const ACCOUNTS_KEY = 'stats-accounts';

    public const ACCOUNTS_TTL = 60;

    public function __construct(
        private readonly CoreClient $core,
        private readonly Cache $cache,
        private readonly ValkeyHealth $valkey,
    ) {}

    public function __invoke(Request $request): Response
    {
        $response = $this->core->get('/stats/public', [], Actor::fromRequest($request));
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }

        $accounts = $this->accounts();

        return response()->view('stats', [
            'stats' => PublicStats::fromArray($response->json, $accounts),
            'accounts' => $accounts,
        ]);
    }

    public function accounts(): ?int
    {
        $cached = null;
        if ($this->valkey->available()) {
            try {
                $cached = $this->cache->get(self::ACCOUNTS_KEY);
            } catch (Throwable $exception) {
                $this->valkey->failed($exception);
            }
        }
        if (is_int($cached) && $cached >= 0) {
            return $cached;
        }
        $row = DB::selectOne('SELECT count(*) AS n FROM users');
        $count = is_object($row) ? ($row->n ?? null) : null;
        if (! is_int($count) || $count < 0) {
            return null;
        }
        if ($this->valkey->available()) {
            try {
                $this->cache->put(self::ACCOUNTS_KEY, $count, self::ACCOUNTS_TTL);
            } catch (Throwable $exception) {
                $this->valkey->failed($exception);
            }
        }

        return $count;
    }
}
