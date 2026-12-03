<?php

declare(strict_types=1);

namespace App\Http\Controllers\Admin;

use App\Auth\AdminAudit;
use App\Core\Admin\Moderation;
use App\Pay\PayClient;
use App\Support\ValkeyHealth;
use Illuminate\Contracts\Cache\Repository as Cache;
use Illuminate\Http\Request;
use Illuminate\View\View;

final class TransfersController extends AdminController
{
    public const STATE = 'seen|final|orphaned|reversed|dust';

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

    public function index(Request $request, ?string $state = null, ?string $cursor = null): View
    {
        $page = $this->pay->transfers($this->actor($request), $state, $cursor);
        $next = null;
        if ($page->next !== null) {
            $next = $state === null
                ? route('admin.payments.transfers.after', ['cursor' => $page->next])
                : route('admin.payments.transfers.status.after', ['state' => $state, 'cursor' => $page->next]);
        }

        return $this->page('admin.payments.transfers', ['items' => $page->items, 'state' => $state, 'next' => $next], $request);
    }

    public function show(Request $request, string $uuid): View
    {
        return $this->page('admin.payments.transfer', ['transfer' => $this->pay->transfer($this->actor($request), $uuid)], $request);
    }
}
