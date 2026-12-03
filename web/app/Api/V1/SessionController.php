<?php

declare(strict_types=1);

namespace App\Api\V1;

use App\Api\ApiError;
use App\Api\Body;
use App\Api\Middleware\Csrf;
use App\Api\Respond;
use App\Auth\AccountKeys;
use App\Auth\Authenticator;
use App\Auth\CurrentUser;
use App\Auth\LoginOutcome;
use App\Auth\LoginResult;
use App\Auth\TwoFactor;
use App\Core\Actor;
use App\Core\CoreFailure;
use App\Core\CoreUnavailable;
use App\Core\Ranks;
use App\Http\Middleware\RequireMessages;
use App\Models\User;
use App\Support\Prefs\Themes;
use Carbon\CarbonImmutable;
use Illuminate\Http\JsonResponse;
use Illuminate\Http\Request;
use Illuminate\Http\Response;

final readonly class SessionController
{
    public const USERNAME_MAX = 64;

    public const CODE_MAX = 64;

    public function __construct(
        private Authenticator $authenticator,
        private TwoFactor $twoFactor,
        private Ranks $ranks,
        private Csrf $csrf,
    ) {}

    public function show(Request $request): JsonResponse
    {
        $user = $request->user();
        $member = $user instanceof User;
        $rank = $member ? $this->rank($request) : null;
        $reauthAt = $member ? $request->session()->get(Authenticator::REAUTH_AT) : null;

        return Respond::secret([
            'account' => $member ? self::account($user, $rank) : null,
            'csrf_token' => $this->csrf->token($request),
            'locale' => app()->getLocale(),
            'theme' => Themes::effective($member ? $user->theme : Themes::guestTheme($request), $rank),
            'two_factor' => $member ? ['enabled' => $this->twoFactor->isOn($user), 'confirmed' => Authenticator::hasSecondFactor($request)] : null,
            'reauth_until' => is_int($reauthAt) && Authenticator::isReauthFresh($request) ? self::time($reauthAt + Authenticator::REAUTH_TTL) : null,
            'messages_ready' => $member && RequireMessages::on(),
        ]);
    }

    public function store(Request $request): JsonResponse
    {
        if ($request->user() instanceof User) {
            throw ApiError::forbidden('forbidden', 'signed_in');
        }
        $body = Body::object($request, ['username', 'password_proof']);
        $username = Body::string($body, 'username', self::USERNAME_MAX) ?? '';
        $proof = AccountKeys::proof($body['password_proof'] ?? null);
        if ($username === '' || $proof === null) {
            throw ApiError::invalid(array_filter(['username' => $username === '' ? ['required'] : null, 'password_proof' => $proof === null ? ['invalid'] : null]));
        }

        return $this->answer($request, $this->authenticator->attempt($request, $username, $proof));
    }

    public function twoFactor(Request $request): JsonResponse
    {
        $user = $this->authenticator->pendingUser($request);
        if ($user === null) {
            throw ApiError::forbidden('forbidden', 'no_pending_sign_in');
        }
        $body = Body::object($request, ['code']);
        $code = Body::string($body, 'code', self::CODE_MAX) ?? '';
        if ($code === '') {
            throw ApiError::field('code', 'required');
        }

        return $this->answer($request, $this->authenticator->attemptSecondFactor($request, $user, $code));
    }

    public function reauth(Request $request): JsonResponse
    {
        $user = CurrentUser::of($request);
        $body = Body::object($request, ['password_proof']);
        $proof = AccountKeys::proof($body['password_proof'] ?? null);
        if ($proof === null) {
            throw ApiError::field('password_proof', 'invalid');
        }
        $result = $this->authenticator->reauthenticate($request, $user, $proof);
        if ($result->outcome === LoginOutcome::Throttled) {
            throw ApiError::rateLimited($result->retryAfter);
        }
        if ($result->outcome !== LoginOutcome::Success) {
            throw ApiError::field('password_proof', 'invalid');
        }
        $at = $request->session()->get(Authenticator::REAUTH_AT);

        return Respond::secret(['reauth_until' => self::time((is_int($at) ? $at : CarbonImmutable::now()->getTimestamp()) + Authenticator::REAUTH_TTL), 'csrf_token' => $this->csrf->token($request)]);
    }

    public function destroy(Request $request): Response
    {
        $this->authenticator->logout($request);

        return Respond::noContent();
    }

    /** @return array{id: string, username: string, role: string, rank: string|null, created_at: string|null} */
    public static function account(User $user, ?string $rank): array
    {
        return [
            'id' => $user->id,
            'username' => $user->username,
            'role' => in_array($user->role, Actor::ROLES, true) ? $user->role : 'user',
            'rank' => $rank,
            'created_at' => $user->created_at instanceof CarbonImmutable ? $user->created_at->utc()->format('Y-m-d\TH:i:s\Z') : null,
        ];
    }

    public static function time(int $timestamp): string
    {
        return CarbonImmutable::createFromTimestampUTC($timestamp)->format('Y-m-d\TH:i:s\Z');
    }

    /** @return 'rich'|'elite'|null */
    private function rank(Request $request): ?string
    {
        try {
            return $this->ranks->accountLimits($request->session(), Actor::fromRequest($request))->rank;
        } catch (CoreUnavailable|CoreFailure) {
            return null;
        }
    }

    private function answer(Request $request, LoginResult $result): JsonResponse
    {
        return match ($result->outcome) {
            LoginOutcome::Success, LoginOutcome::TotpSuccess => $this->signedIn($request),
            LoginOutcome::TotpRequired => Respond::secret(['next' => 'two_factor', 'methods' => ['totp', 'recovery_code'], 'csrf_token' => $this->csrf->token($request)], 202),
            LoginOutcome::LegacyRequired => Respond::secret(['next' => 'upgrade', 'methods' => ['password'], 'csrf_token' => $this->csrf->token($request)], 202),
            LoginOutcome::Throttled => throw ApiError::rateLimited($result->retryAfter),
            LoginOutcome::Banned => throw ApiError::forbidden('forbidden', 'banned'),
            LoginOutcome::TotpFailed => throw ApiError::field('code', $result->pendingDiscarded ? 'expired' : 'invalid'),
            default => throw ApiError::invalid(['credentials' => ['invalid']]),
        };
    }

    private function signedIn(Request $request): JsonResponse
    {
        $user = $request->user();
        if (! $user instanceof User) {
            throw new ApiError(500, 'internal');
        }

        return Respond::secret(['account' => self::account($user, $this->rank($request)), 'csrf_token' => $this->csrf->token($request)]);
    }
}
