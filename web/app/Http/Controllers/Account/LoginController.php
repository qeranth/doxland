<?php

declare(strict_types=1);

namespace App\Http\Controllers\Account;

use App\Auth\AccountKeys;
use App\Auth\Authenticator;
use App\Auth\FormInput;
use App\Auth\LoginOutcome;
use App\Auth\LoginResult;
use App\Auth\ReturnPath;
use App\Auth\Text;
use App\Auth\WebAuthn\Passkeys;
use App\Auth\WebAuthn\Verifier;
use App\Http\Controllers\Controller;
use App\Http\Middleware\SecurityHeaders;
use Illuminate\Http\JsonResponse;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\View\View;

final class LoginController extends Controller
{
    public const LEGACY_FLASH = 'legacy_upgrade';

    public const LEGACY_USER_FLASH = 'legacy_upgrade_user';

    public function __construct(
        private readonly Authenticator $authenticator,
        private readonly Passkeys $passkeys,
    ) {}

    public function show(Request $request): View
    {
        SecurityHeaders::allowCryptoWorker($request);
        $legacyUser = $request->session()->get(self::LEGACY_USER_FLASH);

        return view('account.login', [
            'passkeyOptions' => $this->passkeys->available() ? $this->passkeys->requestIsland($request->session(), ['login'], null) : null,
            'legacyUpgrade' => $request->session()->get(self::LEGACY_FLASH) === true,
            'legacyUser' => is_string($legacyUser) ? $legacyUser : null,
        ]);
    }

    public function passkey(Request $request): RedirectResponse
    {
        $response = FormInput::string($request, 'passkey_response', Verifier::MAX_RESPONSE);
        if ($response === null || $response === '') {
            return $this->failed(Text::get('account.passkeys.errors.failed'), null);
        }
        $result = $this->authenticator->attemptPasskeyLogin($request, $response);

        return match ($result->outcome) {
            LoginOutcome::PasskeySuccess => redirect()->to(ReturnPath::afterLogin($request), 303),
            LoginOutcome::Throttled => $this->failed(Text::get('account.login.throttled', ['minutes' => (int) ceil($result->retryAfter / 60)]), null),
            LoginOutcome::Banned => $this->failed(Text::get('account.login.banned'), null),
            LoginOutcome::PasskeySuspended => $this->failed(Text::get('validation.codes.passkey_suspended'), null),
            default => $this->failed(Text::get('account.passkeys.errors.failed'), null),
        };
    }

    public function store(Request $request): RedirectResponse|JsonResponse
    {
        $username = FormInput::string($request, 'username', 64);
        if ($username === null || $username === '') {
            return $this->answer($request, new LoginResult(LoginOutcome::BadCredentials), null);
        }
        $proof = AccountKeys::proof($request->input('password_proof'));
        if ($request->input('legacy_upgrade') === '1') {
            $password = FormInput::string($request, 'password', 1024);
            if ($password === null || $password === '') {
                return $this->answer($request, new LoginResult(LoginOutcome::BadCredentials), $username);
            }
            $result = $this->authenticator->attemptLegacyUpgrade($request, $username, $password, $proof, AccountKeys::vaultWrap($request->input('vault_wrap')));
        } else {
            $result = $this->authenticator->attempt($request, $username, $proof);
        }

        return $this->answer($request, $result, $username);
    }

    public function destroy(Request $request): RedirectResponse
    {
        $this->authenticator->logout($request);

        return redirect()->route('home', [], 303);
    }

    private function answer(Request $request, LoginResult $result, ?string $username): RedirectResponse|JsonResponse
    {
        $json = $request->expectsJson();
        $message = match ($result->outcome) {
            LoginOutcome::Throttled => Text::get('account.login.throttled', ['minutes' => (int) ceil($result->retryAfter / 60)]),
            LoginOutcome::Banned => Text::get('account.login.banned'),
            default => Text::get('account.login.invalid'),
        };
        if ($result->outcome === LoginOutcome::Success) {
            $location = ReturnPath::afterLogin($request);

            return $json ? response()->json(['status' => 'ok', 'location' => $location]) : redirect()->to($location, 303);
        }
        if ($result->outcome === LoginOutcome::TotpRequired) {
            return $json
                ? response()->json(['status' => 'second_factor', 'location' => route('login.2fa', [], false)])
                : redirect()->route('login.2fa', [], 303);
        }
        if ($result->outcome === LoginOutcome::LegacyRequired) {
            if ($json) {
                return response()->json(['status' => 'legacy_password_required', 'user' => $result->userId], 409);
            }
            $request->session()->flash(self::LEGACY_FLASH, true);
            $request->session()->flash(self::LEGACY_USER_FLASH, $result->userId);

            return redirect()->route('login', [], 303)->withInput(self::kept($username));
        }
        if ($json) {
            [$status, $code] = match ($result->outcome) {
                LoginOutcome::Throttled => [429, 'throttled'],
                LoginOutcome::Banned => [403, 'banned'],
                default => [422, 'invalid'],
            };
            $headers = $result->outcome === LoginOutcome::Throttled ? ['Retry-After' => (string) max(1, $result->retryAfter)] : [];

            return response()->json(['status' => $code, 'message' => $message], $status, $headers);
        }

        return $this->failed($message, $username);
    }

    private function failed(string $message, ?string $username): RedirectResponse
    {
        return redirect()->route('login', [], 303)->withErrors(['login' => $message])->withInput(self::kept($username));
    }

    /** @return array<string, string> */
    private static function kept(?string $username): array
    {
        return $username !== null && $username !== '' && preg_match('/\A[^\p{C}]{1,64}\z/u', $username) === 1 ? ['username' => $username] : [];
    }
}
