<?php

declare(strict_types=1);

namespace App\Http\Controllers\Account;

use App\Auth\Authenticator;
use App\Auth\FormInput;
use App\Auth\LoginOutcome;
use App\Auth\ReturnPath;
use App\Auth\Text;
use App\Auth\TwoFactor;
use App\Auth\WebAuthn\Passkeys;
use App\Auth\WebAuthn\PasskeyStore;
use App\Auth\WebAuthn\Verifier;
use App\Http\Controllers\Controller;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\View\View;

final class TwoFactorLoginController extends Controller
{
    public function __construct(
        private readonly Authenticator $authenticator,
        private readonly Passkeys $passkeys,
        private readonly PasskeyStore $store,
        private readonly TwoFactor $twoFactor,
    ) {}

    public function show(Request $request): View|RedirectResponse
    {
        $user = $this->authenticator->pendingUser($request);
        if ($user === null) {
            return redirect()->route('login', [], 303);
        }
        $passkey = $this->passkeys->available() && $this->store->hasActive($user->id);

        return view('account.login-2fa', [
            'hasTotp' => $this->twoFactor->hasTotp($user),
            'passkeyOptions' => $passkey ? $this->passkeys->requestIsland($request->session(), ['second_factor'], $user) : null,
        ]);
    }

    public function passkey(Request $request): RedirectResponse
    {
        $user = $this->authenticator->pendingUser($request);
        if ($user === null) {
            return redirect()->route('login', [], 303)->withErrors(['login' => Text::get('account.login.pending_expired')]);
        }
        $response = FormInput::string($request, 'passkey_response', Verifier::MAX_RESPONSE) ?? '';
        $result = $response === '' ? null : $this->authenticator->attemptPasskeySecondFactor($request, $user, $response);
        if ($result?->outcome === LoginOutcome::SecondFactorPasskey) {
            return redirect()->to(ReturnPath::afterLogin($request), 303);
        }
        if ($result !== null && $result->pendingDiscarded) {
            return redirect()->route('login', [], 303)->withErrors(['login' => Text::get('account.login.code_attempts_exhausted')]);
        }
        $message = $result?->outcome === LoginOutcome::PasskeySuspended ? 'validation.codes.passkey_suspended' : 'account.passkeys.errors.failed';

        return redirect()->route('login.2fa', [], 303)->withErrors(['passkey' => Text::get($message)]);
    }

    public function store(Request $request): RedirectResponse
    {
        $user = $this->authenticator->pendingUser($request);
        if ($user === null) {
            return redirect()->route('login', [], 303)->withErrors(['login' => Text::get('account.login.pending_expired')]);
        }
        $code = FormInput::string($request, 'code', 32) ?? '';
        $result = $this->authenticator->attemptSecondFactor($request, $user, $code);
        if ($result->outcome === LoginOutcome::TotpSuccess) {
            return redirect()->to(ReturnPath::afterLogin($request), 303);
        }
        if ($result->pendingDiscarded) {
            return redirect()->route('login', [], 303)->withErrors(['login' => Text::get('account.login.code_attempts_exhausted')]);
        }

        return redirect()->route('login.2fa', [], 303)->withErrors(['code' => Text::get('account.login.code_invalid')]);
    }
}
