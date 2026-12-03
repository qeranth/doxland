<?php

declare(strict_types=1);

namespace App\Http\Controllers\Account;

use App\Auth\CurrentUser;
use App\Core\Actor;
use App\Core\SocialApi;
use App\Http\Controllers\Controller;
use Illuminate\Http\Request;
use Illuminate\Http\Response;

final class BadgesController extends Controller
{
    public function __construct(private readonly SocialApi $social) {}

    public function show(Request $request): Response
    {
        return response()->view('account.badges', [
            'badges' => $this->social->badges(Actor::fromRequest($request), CurrentUser::of($request)->id),
        ]);
    }
}
