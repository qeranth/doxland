<?php

declare(strict_types=1);

namespace App\Http\Controllers\Account;

use App\Auth\Authenticator;
use App\Auth\CurrentUser;
use App\Auth\SessionRegistry;
use App\Auth\Text;
use App\Http\Controllers\Controller;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\View\View;

final class SessionController extends Controller
{
    public function __construct(
        private readonly SessionRegistry $sessions,
        private readonly Authenticator $authenticator,
    ) {}

    public function index(Request $request): View
    {
        return view('account.sessions', [
            'sessions' => $this->sessions->active(CurrentUser::of($request)),
            'currentId' => CurrentUser::sessionId($request),
        ]);
    }

    public function revoke(Request $request, string $uuid): RedirectResponse
    {
        $user = CurrentUser::of($request);
        if ($uuid === CurrentUser::sessionId($request)) {
            $this->authenticator->logout($request);

            return redirect()->route('login', [], 303);
        }
        if (! $this->sessions->revoke($user, $uuid)) {
            return redirect()->route('account.sessions', [], 303)->withErrors(['session' => Text::get('account.sessions.not_found')]);
        }
        $request->session()->flash('notice', ['type' => 'ok', 'text' => Text::get('account.sessions.revoked')]);

        return redirect()->route('account.sessions', [], 303);
    }

    public function revokeOthers(Request $request): RedirectResponse
    {
        $user = CurrentUser::of($request);
        $current = CurrentUser::sessionId($request);
        if ($current === null) {
            abort(404);
        }
        $count = $this->sessions->revokeAll($user->id, $current);
        $request->session()->flash('notice', ['type' => 'ok', 'text' => Text::get('account.sessions.revoked_others', ['count' => $count])]);

        return redirect()->route('account.sessions', [], 303);
    }

    public function revokeAll(Request $request): RedirectResponse
    {
        $user = CurrentUser::of($request);
        $this->sessions->revokeAll($user->id);
        $this->authenticator->logout($request);
        $request->session()->flash('notice', ['type' => 'ok', 'text' => Text::get('account.sessions.revoked_all')]);

        return redirect()->route('login', [], 303);
    }
}
