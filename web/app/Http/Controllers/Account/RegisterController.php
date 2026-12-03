<?php

declare(strict_types=1);

namespace App\Http\Controllers\Account;

use App\Auth\AccountKeys;
use App\Auth\Authenticator;
use App\Auth\ClientIp;
use App\Auth\FormInput;
use App\Auth\Text;
use App\Auth\Throttle;
use App\Auth\ThrottleRule;
use App\Auth\UsernamePolicy;
use App\Core\Actor;
use App\Core\Admin\AccountApi;
use App\Core\CoreFailure;
use App\Core\CoreUnavailable;
use App\Core\PowChallenges;
use App\Http\Controllers\Controller;
use App\Http\Middleware\SecurityHeaders;
use App\Models\User;
use App\Social\Directory;
use App\Support\Metrics;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Str;
use Illuminate\View\View;

final class RegisterController extends Controller
{
    public const PENDING_ID = 'register_user_id';

    private const UUID = '/\\A[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}\\z/';

    public function __construct(
        private readonly Authenticator $authenticator,
        private readonly Throttle $throttle,
        private readonly PowChallenges $challenges,
        private readonly AccountApi $account,
        private readonly Metrics $metrics,
        private readonly AccountKeys $keys,
        private readonly Directory $directory,
    ) {}

    public function show(Request $request): View
    {
        try {
            $challenge = $this->challenges->issue('register', Actor::anonymous((string) $request->ip()));
        } catch (CoreUnavailable|CoreFailure) {
            $challenge = null;
        }

        SecurityHeaders::allowCryptoWorker($request);

        return view('account.register', ['challenge' => $challenge, 'userId' => self::pendingId($request)]);
    }

    public function store(Request $request): RedirectResponse
    {
        $ipHash = ClientIp::hash($request);
        $solution = PowChallenges::solution($request->input('pow_challenge'), $request->input('pow_nonce'), 'register');
        if ($solution === false) {
            return $this->failed(['pow' => Text::get('account.register.pow_invalid')], 'pow_invalid');
        }
        $rule = $solution === null ? ThrottleRule::RegisterWithoutPow : ThrottleRule::RegisterWithPow;
        $blocked = $this->throttle->attempt($rule, $ipHash);
        if ($blocked > 0) {
            return $this->failed(['register' => Text::get('account.register.throttled', ['minutes' => (int) ceil($blocked / 60)])], 'throttled');
        }

        $username = UsernamePolicy::normalise(FormInput::string($request, 'username', 64) ?? '');
        $proof = AccountKeys::proof($request->input('password_proof'));
        $wrap = AccountKeys::vaultWrap($request->input('vault_wrap'));
        $errors = [];
        $usernameViolation = UsernamePolicy::violation($username);
        if ($usernameViolation !== null) {
            $errors['username'] = Text::get('account.errors.'.$usernameViolation);
        }
        $id = self::pendingId($request);
        if ($proof === null || $wrap === null || ! hash_equals($id, FormInput::string($request, 'user_id', 36) ?? '')) {
            $errors['password'] = Text::get('account.errors.keys_required');
        }
        if ($request->input('no_reset') !== '1') {
            $errors['no_reset'] = Text::get('account.errors.understand_required');
        }
        if ($errors !== [] || $proof === null || $wrap === null) {
            return $this->failed($errors, 'invalid', $usernameViolation === null ? $username : '');
        }

        if ($solution !== null) {
            $verified = $this->account->verifyPow(Actor::anonymous((string) $request->ip()), $solution['challenge'], $solution['nonce']);
            if (! $verified->ok() || ($verified->json['valid'] ?? false) !== true) {
                if (! in_array($verified->status, [422, 429], true)) {
                    throw CoreFailure::from($verified);
                }

                return $this->failed(['pow' => Text::get('account.register.pow_invalid')], 'pow_invalid', $username);
            }
        }

        $user = DB::transaction(function () use ($username, $proof, $wrap, $id): ?User {
            UsernamePolicy::lock($username);
            if (UsernamePolicy::isTaken($username) || User::query()->whereKey($id)->exists()) {
                return null;
            }
            $this->keys->ensureUserKey($id);
            DB::insert(
                <<<'SQL'
                    INSERT INTO users (id, username, password, role, locale, auth_scheme, auth_verifier, vault_wrap_sealed, vault_v, directory_version)
                    VALUES (?, ?, '', 'user', ?, 2, decode(?, 'hex'), decode(?, 'hex'), 1, 1)
                    SQL,
                [$id, $username, app()->getLocale(), bin2hex($this->keys->verifier($id, $proof)), bin2hex($this->keys->sealWrap($id, 1, $wrap))],
            );

            return User::query()->find($id);
        });
        if (! $user instanceof User) {
            return $this->failed(['username' => Text::get('account.errors.username_taken')], 'invalid');
        }
        $request->session()->forget(self::PENDING_ID);
        $this->directory->pushQuietly($user->id);

        $this->metrics->increment('doxland_web_registrations_total', ['result' => 'success']);
        $this->authenticator->login($request, $user, false);
        $request->session()->flash('notice', ['type' => 'ok', 'text' => Text::get('account.register.welcome')]);

        return redirect()->route('account.show', [], 303);
    }

    private static function pendingId(Request $request): string
    {
        $id = $request->session()->get(self::PENDING_ID);
        if (! is_string($id) || preg_match(self::UUID, $id) !== 1) {
            $id = mb_strtolower((string) Str::uuid7());
            $request->session()->put(self::PENDING_ID, $id);
        }

        return $id;
    }

    /** @param array<string, string> $errors */
    private function failed(array $errors, string $result, string $username = ''): RedirectResponse
    {
        $this->metrics->increment('doxland_web_registrations_total', ['result' => $result]);
        $redirect = redirect()->route('register', [], 303)->withErrors($errors);

        return $username === '' ? $redirect : $redirect->withInput(['username' => $username]);
    }
}
