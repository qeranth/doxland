<?php

declare(strict_types=1);

namespace App\Http\Controllers\Account;

use App\Auth\AccountKeys;
use App\Auth\CurrentUser;
use App\Auth\PasswordChange;
use App\Auth\Text;
use App\Http\Controllers\Controller;
use App\Http\Middleware\SecurityHeaders;
use App\Support\Nav\Nav;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\View\View;

final class PasswordController extends Controller
{
    public function __construct(
        private readonly AccountKeys $keys,
        private readonly PasswordChange $change,
    ) {}

    public function show(Request $request): View
    {
        SecurityHeaders::allowCryptoWorker($request);
        Nav::classify($request, 'protected');
        $user = CurrentUser::of($request);

        return view('account.password', [
            'vaultWrap' => $this->keys->wrapOf($user),
            'legacyAccount' => ! $user->usesAccountKeys(),
        ]);
    }

    public function update(Request $request): RedirectResponse
    {
        $user = CurrentUser::of($request);
        [$outcome, $blocked] = $this->change->change(
            $user,
            CurrentUser::sessionId($request),
            AccountKeys::proof($request->input('current_password_proof')),
            AccountKeys::proof($request->input('new_password_proof')),
            AccountKeys::vaultWrap($request->input('vault_wrap')),
        );
        $error = match ($outcome) {
            PasswordChange::THROTTLED => ['password' => Text::get('account.password.throttled', ['minutes' => (int) ceil($blocked / 60)])],
            PasswordChange::LEGACY => ['password' => Text::get('account.errors.legacy_sign_in_required')],
            PasswordChange::KEYS_REQUIRED => ['password' => Text::get('account.errors.keys_required')],
            PasswordChange::WRONG_CURRENT => ['current_password' => Text::get('account.reauth.invalid')],
            PasswordChange::UNCHANGED => ['password' => Text::get('account.errors.password_unchanged')],
            PasswordChange::RACED => ['password' => Text::get('account.errors.password_changed_elsewhere')],
            default => null,
        };
        if ($error !== null) {
            return $this->failed($error);
        }
        $request->session()->regenerate(true);
        $request->session()->flash('notice', ['type' => 'ok', 'text' => Text::get('account.password.changed')]);

        return redirect()->route('account.show', [], 303);
    }

    /** @param array<string, string> $errors */
    private function failed(array $errors): RedirectResponse
    {
        return redirect()->route('account.password', [], 303)->withErrors($errors);
    }
}
