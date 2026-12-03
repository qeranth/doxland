<?php

declare(strict_types=1);

namespace App\Auth;

use App\Auth\WebAuthn\Base64Url;
use App\Auth\WebAuthn\PasskeyFailure;
use App\Auth\WebAuthn\Passkeys;
use App\Auth\WebAuthn\PasskeyStore;
use App\Auth\WebAuthn\StrictJson;
use App\Auth\WebAuthn\Verifier;
use App\Models\User;
use Carbon\CarbonImmutable;
use Illuminate\Http\Request;
use Illuminate\Support\Facades\Auth;
use Illuminate\Support\Facades\DB;

final readonly class Authenticator
{
    public const PENDING = 'doxland.pending';

    public const PENDING_TTL = 300;

    public const SECOND_FACTOR_AT = 'doxland.2fa_at';

    public const REAUTH_AT = 'doxland.reauth_at';

    public const REAUTH_TTL = 900;

    public const INTENDED = 'doxland.intended';

    public const LOCKOUT_SECONDS = 900;

    public const KEYRING_MARKER = 'doxland.keyring_marker';

    public function __construct(
        private Throttle $throttle,
        private SessionRegistry $sessions,
        private TwoFactor $twoFactor,
        private LoginLog $log,
        private PasswordVerifier $passwords,
        private Passkeys $passkeys,
        private Verifier $verifier,
        private PasskeyStore $store,
        private AccountKeys $keys,
    ) {}

    public function attempt(Request $request, string $input, #[\SensitiveParameter] ?string $authKey): LoginResult
    {
        $username = mb_substr(UsernamePolicy::normalise($input), 0, 64);
        $ipHash = ClientIp::hash($request);
        $blocked = $this->throttled($username, $ipHash);
        if ($blocked > 0) {
            $this->log->record($username, $this->find($username)?->id, $ipHash, LoginOutcome::Throttled);

            return new LoginResult(LoginOutcome::Throttled, $blocked);
        }

        $user = $this->find($username);
        if ($user !== null && ! $user->usesAccountKeys()) {
            $this->keys->dummy($authKey);

            return new LoginResult(LoginOutcome::LegacyRequired, userId: $user->id);
        }
        if ($user === null || ! $this->keys->matches($user, $authKey)) {
            if ($user === null) {
                $this->keys->dummy($authKey);
            }
            $this->recordFailure($username);
            $this->log->record($username, $user?->id, $ipHash, LoginOutcome::BadCredentials);

            return new LoginResult(LoginOutcome::BadCredentials);
        }

        return $this->complete($request, $user, $username, $ipHash);
    }

    public function attemptLegacyUpgrade(Request $request, string $input, #[\SensitiveParameter] string $password, #[\SensitiveParameter] ?string $authKey, ?string $wrap): LoginResult
    {
        $username = mb_substr(UsernamePolicy::normalise($input), 0, 64);
        $ipHash = ClientIp::hash($request);
        $blocked = $this->throttled($username, $ipHash);
        if ($blocked > 0) {
            $this->log->record($username, $this->find($username)?->id, $ipHash, LoginOutcome::Throttled);

            return new LoginResult(LoginOutcome::Throttled, $blocked);
        }

        $user = $this->find($username);
        $legacy = $user !== null && ! $user->usesAccountKeys();
        $valid = $this->checkPassword($password, $legacy ? $user->password : null);
        if (! $legacy || ! $valid || $authKey === null || $wrap === null) {
            $this->recordFailure($username);
            $this->log->record($username, $user?->id, $ipHash, LoginOutcome::BadCredentials);

            return new LoginResult(LoginOutcome::BadCredentials);
        }
        if ($user->isBanned()) {
            $this->log->record($username, $user->id, $ipHash, LoginOutcome::Banned);

            return new LoginResult(LoginOutcome::Banned);
        }
        $hash = $user->password;
        $upgraded = DB::transaction(function () use ($user, $authKey, $wrap, $hash): bool {
            $this->keys->ensureUserKey($user->id);

            return DB::update(
                <<<'SQL'
                    UPDATE users
                    SET auth_scheme = 2, auth_verifier = decode(?, 'hex'), vault_wrap_sealed = decode(?, 'hex'), vault_v = 1, password = '', updated_at = now()
                    WHERE id = ? AND auth_scheme = 1 AND password = ?
                    SQL,
                [bin2hex($this->keys->verifier($user->id, $authKey)), bin2hex($this->keys->sealWrap($user->id, 1, $wrap)), $user->id, $hash],
            ) === 1;
        });
        if (! $upgraded) {
            $this->log->record($username, $user->id, $ipHash, LoginOutcome::BadCredentials);

            return new LoginResult(LoginOutcome::BadCredentials);
        }
        $user->refresh();

        return $this->complete($request, $user, $username, $ipHash);
    }

    private function throttled(string $username, string $ipHash): int
    {
        $blocked = $this->throttle->lockedFor('login', $username);
        if ($blocked === 0) {
            $blocked = $this->throttle->attempt(ThrottleRule::LoginIp, $ipHash);
        }
        if ($blocked === 0) {
            $blocked = $this->throttle->attempt(ThrottleRule::LoginUsername, $username);
        }

        return $blocked;
    }

    private function complete(Request $request, User $user, string $username, string $ipHash): LoginResult
    {
        $this->throttle->clear(ThrottleRule::LoginFailures, $username);
        $this->throttle->clear(ThrottleRule::LoginUsername, $username);
        if ($user->isBanned()) {
            $this->log->record($username, $user->id, $ipHash, LoginOutcome::Banned);

            return new LoginResult(LoginOutcome::Banned);
        }
        if ($this->twoFactor->isOn($user)) {
            $request->session()->regenerate(true);
            $request->session()->put(self::PENDING, ['user_id' => $user->id, 'at' => CarbonImmutable::now()->getTimestamp()]);
            $this->log->record($username, $user->id, $ipHash, LoginOutcome::TotpRequired);

            return new LoginResult(LoginOutcome::TotpRequired);
        }
        $this->login($request, $user, false);
        $this->log->record($username, $user->id, $ipHash, LoginOutcome::Success);

        return new LoginResult(LoginOutcome::Success);
    }

    public function pendingUser(Request $request): ?User
    {
        $pending = $request->session()->get(self::PENDING);
        if (! is_array($pending) || ! is_string($pending['user_id'] ?? null) || ! is_int($pending['at'] ?? null)) {
            $request->session()->forget(self::PENDING);

            return null;
        }
        $age = CarbonImmutable::now()->getTimestamp() - $pending['at'];
        $user = $age >= 0 && $age <= self::PENDING_TTL ? User::query()->find($pending['user_id']) : null;
        if (! $user instanceof User
            || $user->isBanned()
            || $user->password_changed_at->getTimestamp() > $pending['at']
            || ! $this->twoFactor->isOn($user)) {
            $request->session()->forget(self::PENDING);

            return null;
        }

        return $user;
    }

    public function attemptSecondFactor(Request $request, User $user, string $code): LoginResult
    {
        $ipHash = ClientIp::hash($request);
        $blocked = $this->throttle->attempt(ThrottleRule::TwoFactorLogin, $user->id);
        if ($blocked > 0) {
            $request->session()->forget(self::PENDING);
            $this->log->record($user->username, $user->id, $ipHash, LoginOutcome::Throttled);

            return new LoginResult(LoginOutcome::Throttled, $blocked, true);
        }
        if (! $this->twoFactor->verifyAny($user, $code, CarbonImmutable::now()->getTimestamp())) {
            $this->log->record($user->username, $user->id, $ipHash, LoginOutcome::TotpFailed);
            $exhausted = $this->throttle->attempts(ThrottleRule::TwoFactorLogin, $user->id) >= ThrottleRule::TwoFactorLogin->maxAttempts();
            if ($exhausted) {
                $request->session()->forget(self::PENDING);
            }

            return new LoginResult(LoginOutcome::TotpFailed, 0, $exhausted);
        }
        $this->login($request, $user, true);
        $this->log->record($user->username, $user->id, $ipHash, LoginOutcome::TotpSuccess);

        return new LoginResult(LoginOutcome::TotpSuccess);
    }

    public function attemptPasskeyLogin(Request $request, string $response): LoginResult
    {
        $ipHash = ClientIp::hash($request);
        $blocked = $this->throttle->attempt(ThrottleRule::LoginIp, $ipHash);
        if ($blocked > 0) {
            $this->passkeys->count('login', 'throttled');
            $this->log->record('', null, $ipHash, LoginOutcome::Throttled);

            return new LoginResult(LoginOutcome::Throttled, $blocked);
        }
        try {
            $assertion = $this->passkeys->assert($request->session(), 'login', 'login', $response, null);
        } catch (PasskeyFailure $failure) {
            $this->recordPasskeyFailure($request, $failure, $ipHash);

            return new LoginResult($failure->suspended() ? LoginOutcome::PasskeySuspended : ($failure->reason === 'banned' ? LoginOutcome::Banned : LoginOutcome::PasskeyFailed));
        }
        $user = $assertion->user;
        $locked = $this->throttle->lockedFor('login', $user->username);
        if ($locked > 0) {
            $this->log->record($user->username, $user->id, $ipHash, LoginOutcome::Throttled);

            return new LoginResult(LoginOutcome::Throttled, $locked);
        }
        $this->login($request, $user, true);
        $this->log->record($user->username, $user->id, $ipHash, LoginOutcome::PasskeySuccess);

        return new LoginResult(LoginOutcome::PasskeySuccess);
    }

    public function attemptPasskeySecondFactor(Request $request, User $user, string $response): LoginResult
    {
        $ipHash = ClientIp::hash($request);
        $blocked = $this->throttle->attempt(ThrottleRule::TwoFactorLogin, $user->id);
        if ($blocked > 0) {
            $request->session()->forget(self::PENDING);
            $this->passkeys->count('second_factor', 'throttled');
            $this->log->record($user->username, $user->id, $ipHash, LoginOutcome::Throttled);

            return new LoginResult(LoginOutcome::Throttled, $blocked, true);
        }
        try {
            $this->passkeys->assert($request->session(), 'second_factor', 'second_factor', $response, $user);
        } catch (PasskeyFailure $failure) {
            $this->log->record($user->username, $user->id, $ipHash, $failure->suspended() ? LoginOutcome::PasskeySuspended : LoginOutcome::PasskeyFailed);
            $exhausted = $this->throttle->attempts(ThrottleRule::TwoFactorLogin, $user->id) >= ThrottleRule::TwoFactorLogin->maxAttempts();
            if ($exhausted || $failure->reason === 'banned') {
                $request->session()->forget(self::PENDING);
            }

            return new LoginResult($failure->suspended() ? LoginOutcome::PasskeySuspended : LoginOutcome::PasskeyFailed, 0, $exhausted);
        }
        $this->login($request, $user, true);
        $this->log->record($user->username, $user->id, $ipHash, LoginOutcome::SecondFactorPasskey);

        return new LoginResult(LoginOutcome::SecondFactorPasskey);
    }

    public function reauthenticateWithPasskey(Request $request, User $user, string $response): LoginResult
    {
        $blocked = $this->throttle->attempt(ThrottleRule::Reauth, $user->id);
        if ($blocked > 0) {
            $this->passkeys->count('reauth', 'throttled');

            return new LoginResult(LoginOutcome::Throttled, $blocked);
        }
        try {
            $this->passkeys->assert($request->session(), 'reauth', 'reauth', $response, $user);
        } catch (PasskeyFailure $failure) {
            if ($failure->suspended()) {
                $this->log->record($user->username, $user->id, ClientIp::hash($request), LoginOutcome::PasskeySuspended);
            }

            return new LoginResult($failure->suspended() ? LoginOutcome::PasskeySuspended : LoginOutcome::PasskeyFailed);
        }
        $request->session()->regenerate(true);
        $request->session()->put(self::REAUTH_AT, CarbonImmutable::now()->getTimestamp());

        return new LoginResult(LoginOutcome::Success);
    }

    public function stepUpError(Request $request, User $user, string $form): ?string
    {
        $code = FormInput::string($request, 'code', 32);
        $response = FormInput::string($request, 'stepup_response', Verifier::MAX_RESPONSE);
        $blocked = $this->throttle->attempt(ThrottleRule::TwoFactorLogin, $user->id);
        if ($blocked > 0) {
            return Text::get('account.two_factor.code_throttled', ['minutes' => (int) ceil($blocked / 60)]);
        }
        $passkey = $response !== null && $response !== '';
        $verified = $this->twoFactor->verifyStepUp($request->session(), $user, $form, $code, $response, $this->verifier);
        if ($passkey) {
            $this->passkeys->count('step_up', $verified ? 'ok' : 'failed');
        }
        if (! $verified) {
            return Text::get($passkey ? 'account.passkeys.errors.failed' : 'account.two_factor.code_invalid');
        }
        $this->throttle->release(ThrottleRule::TwoFactorLogin, $user->id);

        return null;
    }

    public function login(Request $request, User $user, bool $secondFactor): void
    {
        $session = $request->session();
        $session->forget([self::PENDING, self::REAUTH_AT, self::SECOND_FACTOR_AT, self::INTENDED, SessionRegistry::KEY, self::KEYRING_MARKER]);
        Auth::guard('web')->login($user);
        $session->regenerateToken();
        $this->sessions->start($request, $user);
        $session->put(self::REAUTH_AT, CarbonImmutable::now()->getTimestamp());
        $session->put(self::KEYRING_MARKER, AccountKeys::encode(random_bytes(32)));
        if ($secondFactor) {
            $session->put(self::SECOND_FACTOR_AT, CarbonImmutable::now()->getTimestamp());
        }
        $user->forceFill(['last_login_at' => CarbonImmutable::now('UTC')->startOfDay()])->save();
    }

    public function logout(Request $request): void
    {
        $this->sessions->end($request);
        Auth::guard('web')->logout();
        $request->session()->invalidate();
        $request->session()->regenerateToken();
    }

    public function reauthenticate(Request $request, User $user, #[\SensitiveParameter] ?string $authKey): LoginResult
    {
        $blocked = $this->throttle->attempt(ThrottleRule::Reauth, $user->id);
        if ($blocked > 0) {
            return new LoginResult(LoginOutcome::Throttled, $blocked);
        }
        if (! $user->usesAccountKeys()) {
            $this->keys->dummy($authKey);

            return new LoginResult(LoginOutcome::LegacyRequired);
        }
        if (! $this->keys->matches($user, $authKey)) {
            return new LoginResult(LoginOutcome::BadCredentials);
        }
        $request->session()->regenerate(true);
        $request->session()->put(self::REAUTH_AT, CarbonImmutable::now()->getTimestamp());

        return new LoginResult(LoginOutcome::Success);
    }

    public function markSecondFactor(Request $request): void
    {
        $request->session()->regenerate(true);
        $request->session()->put(self::SECOND_FACTOR_AT, CarbonImmutable::now()->getTimestamp());
    }

    public static function isReauthFresh(Request $request): bool
    {
        $at = $request->session()->get(self::REAUTH_AT);
        $age = is_int($at) ? CarbonImmutable::now()->getTimestamp() - $at : -1;

        return $age >= 0 && $age <= self::REAUTH_TTL;
    }

    public static function keyringMarker(Request $request): ?string
    {
        if (! $request->hasSession()) {
            return null;
        }
        $marker = $request->session()->get(self::KEYRING_MARKER);

        return is_string($marker) && preg_match(AccountKeys::PROOF, $marker) === 1 ? $marker : null;
    }

    public static function hasSecondFactor(Request $request): bool
    {
        return is_int($request->session()->get(self::SECOND_FACTOR_AT));
    }

    public function checkPassword(#[\SensitiveParameter] string $password, ?string $hash): bool
    {
        return $this->passwords->check($password, $hash);
    }

    private function find(string $username): ?User
    {
        if (! UsernamePolicy::isWellFormed($username)) {
            return null;
        }

        return User::query()->where('username', $username)->first();
    }

    private function recordPasskeyFailure(Request $request, PasskeyFailure $failure, string $ipHash): void
    {
        $user = null;
        $raw = FormInput::string($request, 'passkey_response', Verifier::MAX_RESPONSE);
        if ($raw !== null) {
            try {
                $credential = StrictJson::object($raw, Verifier::MAX_RESPONSE, 6);
                $passkey = $this->store->find(Base64Url::decode($credential['rawId'] ?? null, 1023));
                $user = $passkey === null ? null : User::query()->find($passkey->userId);
            } catch (PasskeyFailure) {
                $user = null;
            }
        }
        if ($user instanceof User) {
            $this->recordFailure($user->username);
            $this->log->record($user->username, $user->id, $ipHash, $failure->suspended() ? LoginOutcome::PasskeySuspended : LoginOutcome::PasskeyFailed);

            return;
        }
        $this->log->record('', null, $ipHash, LoginOutcome::PasskeyFailed);
    }

    private function recordFailure(string $username): void
    {
        if ($this->throttle->hit(ThrottleRule::LoginFailures, $username) >= ThrottleRule::LoginFailures->maxAttempts()) {
            $this->throttle->lock('login', $username, self::LOCKOUT_SECONDS);
            $this->throttle->clear(ThrottleRule::LoginFailures, $username);
        }
    }
}
