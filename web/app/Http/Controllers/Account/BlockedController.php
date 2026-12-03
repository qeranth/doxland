<?php

declare(strict_types=1);

namespace App\Http\Controllers\Account;

use App\Core\Actor;
use App\Core\SocialApi;
use App\Http\Controllers\Controller;
use Illuminate\Http\Request;
use Illuminate\Http\Response;

final class BlockedController extends Controller
{
    public function __construct(private readonly SocialApi $social) {}

    public function index(Request $request, ?string $cursor = null): Response
    {
        $page = $this->social->blocks(Actor::fromRequest($request), $cursor);

        return response()->view('account.blocked', [
            'items' => $page->items,
            'next' => $page->next === null ? null : route('account.blocked.after', ['cursor' => $page->next]),
        ]);
    }
}
