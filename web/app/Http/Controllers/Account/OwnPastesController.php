<?php

declare(strict_types=1);

namespace App\Http\Controllers\Account;

use App\Auth\Authenticator;
use App\Auth\CurrentUser;
use App\Core\Actor;
use App\Core\Admin\UserPastes;
use App\Core\CoreUnavailable;
use App\Http\Controllers\Controller;
use App\Http\Middleware\SecurityHeaders;
use App\Support\Nav\Nav;
use App\View\JsonScript;
use Illuminate\Http\Request;
use Illuminate\View\View;

final class OwnPastesController extends Controller
{
    public function __construct(private readonly UserPastes $pastes) {}

    public function index(Request $request, ?string $cursor = null): View
    {
        $user = CurrentUser::of($request);
        $page = $this->pastes->page(Actor::fromRequest($request), $user->id, $cursor);

        $vaults = [];
        foreach ($page->items as $paste) {
            if ($paste->ownerId !== $user->id) {
                throw CoreUnavailable::malformed('owner');
            }
            if ($paste->e2eRoot !== null) {
                $vaults[] = ['paste' => $paste->id, 'root' => $paste->e2eRoot, 'entry' => $paste->vaultEntry, 'version' => $paste->vaultVersion];
            }
        }
        if ($vaults !== []) {
            SecurityHeaders::allowCryptoWorker($request);
        }
        Nav::classify($request, 'protected');

        return view('account.pastes', [
            'pastes' => $page->items,
            'next' => $page->next === null ? null : route('account.pastes.after', ['cursor' => $page->next]),
            'first' => $cursor === null,
            'vaults' => $vaults === [] ? null : JsonScript::encode($vaults),
            'keyringLocked' => Authenticator::keyringMarker($request) === null,
        ]);
    }
}
