<?php

declare(strict_types=1);

namespace App\Http\Controllers\Account;

use App\Auth\AccountKeys;
use App\Auth\Authenticator;
use App\Auth\CurrentUser;
use App\Auth\FormInput;
use App\Auth\LoginOutcome;
use App\Auth\ReturnPath;
use App\Auth\Text;
use App\Auth\WebAuthn\Passkeys;
use App\Auth\WebAuthn\PasskeyStore;
use App\Auth\WebAuthn\Verifier;
use App\Http\Controllers\Controller;
use App\Http\Middleware\SecurityHeaders;
use App\Support\Nav\Nav;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\View\View;

final class ReauthController extends Controller
{
    public function __construct(
        private readonly Authenticator $authenticator,
        private readonly Passkeys $passkeys,
        private readonly PasskeyStore $store,
    ) {}

    public function show(Request $request): View
    {
        $user = CurrentUser::of($request);
        $passkey = $this->passkeys->available() && $this->store->hasActive($user->id);

        SecurityHeaders::allowCryptoWorker($request);
        Nav::classify($request, 'protected');

        return view('account.reauth', [
            'intended' => ReturnPath::sanitise($request->session()->get(Authenticator::INTENDED)),
            'passkeyOptions' => $passkey ? $this->passkeys->requestIsland($request->session(), ['reauth'], $user) : null,
        ]);
    }

    public function passkey(Request $request): RedirectResponse
    {
        $user = CurrentUser::of($request);
        $response = FormInput::string($request, 'passkey_response', Verifier::MAX_RESPONSE) ?? '';
        $result = $response === '' ? null : $this->authenticator->reauthenticateWithPasskey($request, $user, $response);
        if ($result?->outcome === LoginOutcome::Throttled) {
            return redirect()->route('account.reauth', [], 303)->withErrors([
                'passkey' => Text::get('account.reauth.throttled', ['minutes' => (int) ceil($result->retryAfter / 60)]),
            ]);
        }
        if ($result?->outcome !== LoginOutcome::Success) {
            $message = $result?->outcome === LoginOutcome::PasskeySuspended ? 'validation.codes.passkey_suspended' : 'account.passkeys.errors.failed';

            return redirect()->route('account.reauth', [], 303)->withErrors(['passkey' => Text::get($message)]);
        }

        return redirect()->to(ReturnPath::sanitise($request->session()->pull(Authenticator::INTENDED)), 303);
    }

    public function store(Request $request): RedirectResponse
    {
        $user = CurrentUser::of($request);
        $result = $this->authenticator->reauthenticate($request, $user, AccountKeys::proof($request->input('password_proof')));
        if ($result->outcome === LoginOutcome::Throttled) {
            return redirect()->route('account.reauth', [], 303)->withErrors([
                'password' => Text::get('account.reauth.throttled', ['minutes' => (int) ceil($result->retryAfter / 60)]),
            ]);
        }
        if ($result->outcome === LoginOutcome::LegacyRequired) {
            return redirect()->route('account.reauth', [], 303)->withErrors(['password' => Text::get('account.errors.legacy_sign_in_required')]);
        }
        if ($result->outcome !== LoginOutcome::Success) {
            return redirect()->route('account.reauth', [], 303)->withErrors(['password' => Text::get('account.reauth.invalid')]);
        }

        return redirect()->to(ReturnPath::sanitise($request->session()->pull(Authenticator::INTENDED)), 303);
    }
}
