<?php

declare(strict_types=1);

namespace App\Http\Controllers\Admin;

use App\Auth\AdminAudit;
use App\Core\Admin\Moderation;
use App\Pay\Data\PayRankRow;
use App\Pay\PayClient;
use App\Support\ValkeyHealth;
use Illuminate\Contracts\Cache\Repository as Cache;
use Illuminate\Http\Request;
use Illuminate\View\View;

final class RanksController extends AdminController
{
    public function __construct(
        Moderation $moderation,
        AdminAudit $audit,
        Cache $cache,
        ValkeyHealth $valkey,
        private readonly PayClient $pay,
    ) {
        parent::__construct($moderation, $audit, $cache, $valkey);
    }

    public function allAfter(Request $request, string $cursor): View
    {
        return $this->index($request, null, $cursor);
    }

    public function index(Request $request, ?string $rank = null, ?string $cursor = null): View
    {
        $page = $this->pay->ranks($this->actor($request), $rank, $cursor);
        $next = null;
        if ($page->next !== null) {
            $next = $rank === null
                ? route('admin.ranks.after', ['cursor' => $page->next])
                : route('admin.ranks.rank.after', ['rank' => $rank, 'cursor' => $page->next]);
        }

        return $this->page('admin.ranks', [
            'items' => $page->items,
            'rank' => $rank,
            'next' => $next,
            'usernames' => self::usernames(array_map(static fn (PayRankRow $row): string => $row->userId, $page->items)),
        ], $request);
    }
}
