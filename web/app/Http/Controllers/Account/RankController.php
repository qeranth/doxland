<?php

declare(strict_types=1);

namespace App\Http\Controllers\Account;

use App\Core\Actor;
use App\Core\Ranks;
use App\Http\Controllers\Controller;
use App\Pay\PayClient;
use Illuminate\Http\Request;
use Illuminate\Http\Response;

final class RankController extends Controller
{
    public const SUMMARY_SIZE = 10;

    public function __construct(private readonly PayClient $pay) {}

    public function show(Request $request): Response
    {
        Ranks::forget($request->session());
        $actor = Actor::fromRequest($request);

        return response()->view('account.rank', [
            'account' => $this->pay->account($actor),
            'orders' => $this->pay->accountOrders($actor, null, self::SUMMARY_SIZE)->items,
            'credit' => $this->pay->accountCredit($actor, null, self::SUMMARY_SIZE)->items,
        ]);
    }

    public function orders(Request $request, ?string $cursor = null): Response
    {
        $page = $this->pay->accountOrders(Actor::fromRequest($request), $cursor);

        return response()->view('account.rank-orders', [
            'items' => $page->items,
            'next' => $page->next === null ? null : route('account.rank.orders.after', ['cursor' => $page->next]),
        ]);
    }

    public function credit(Request $request, ?string $cursor = null): Response
    {
        $page = $this->pay->accountCredit(Actor::fromRequest($request), $cursor);

        return response()->view('account.rank-credit', [
            'items' => $page->items,
            'next' => $page->next === null ? null : route('account.rank.credit.after', ['cursor' => $page->next]),
        ]);
    }
}
