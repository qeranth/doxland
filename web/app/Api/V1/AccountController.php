<?php

declare(strict_types=1);

namespace App\Api\V1;

use App\Api\ApiError;
use App\Api\Body;
use App\Api\Respond;
use App\Auth\AccountKeys;
use App\Auth\Authenticator;
use App\Auth\CurrentUser;
use App\Auth\PasswordChange;
use App\Auth\RegisteredSession;
use App\Auth\SessionRegistry;
use App\Auth\TwoFactor;
use App\Auth\WebAuthn\Passkeys;
use App\Auth\WebAuthn\PasskeyStore;
use App\Support\Metrics;
use Carbon\CarbonImmutable;
use Illuminate\Http\JsonResponse;
use Illuminate\Http\Request;
use Illuminate\Http\Response;

final readonly class AccountController
{
    public const UUID = '/\A[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\z/';

    public function __construct(
        private TwoFactor $twoFactor,
        private SessionRegistry $sessions,
        private Passkeys $passkeys,
        private PasskeyStore $store,
        private AccountKeys $keys,
        private Authenticator $authenticator,
        private Metrics $metrics,
        private PasswordChange $change,
    ) {}

    public function security(Request $request): JsonResponse
    {
        $user = CurrentUser::of($request);
        $changed = $user->usesAccountKeys() ? $user->password_changed_at : null;

        return Respond::json(['security' => [
            'password_changed_at' => $changed instanceof CarbonImmutable ? $changed->utc()->format('Y-m-d\TH:i:s\Z') : null,
            'two_factor' => $this->twoFactor->state($user)->value,
            'passkeys' => $this->passkeys->available() ? $this->store->count($user) : null,
            'sessions' => $this->sessions->countActive($user),
        ]]);
    }

    public function sessions(Request $request): JsonResponse
    {
        $user = CurrentUser::of($request);
        $current = CurrentUser::sessionId($request);

        return Respond::json([
            'items' => array_map(static fn (RegisteredSession $session): array => [
                'id' => $session->id,
                'device' => $session->device,
                'current' => $session->id === $current,
                'created_at' => $session->createdAt->utc()->format('Y-m-d\TH:i:s\Z'),
                'last_seen_at' => $session->lastSeenAt->utc()->format('Y-m-d\TH:i:s\Z'),
            ], $this->sessions->active($user)),
        ]);
    }

    public function revokeSession(Request $request, string $uuid): Response
    {
        if (preg_match(self::UUID, $uuid) !== 1) {
            throw ApiError::notFound();
        }
        $user = CurrentUser::of($request);
        if ($uuid === CurrentUser::sessionId($request)) {
            $this->authenticator->logout($request);

            return Respond::noContent();
        }
        if (! $this->sessions->revoke($user, $uuid)) {
            throw ApiError::notFound();
        }
        $this->metrics->increment('doxland_web_sessions_total', ['result' => 'revoked']);

        return Respond::noContent();
    }

    public function revokeOthers(Request $request): JsonResponse
    {
        $user = CurrentUser::of($request);
        $current = CurrentUser::sessionId($request) ?? throw ApiError::forbidden('session_required');
        $count = $this->sessions->revokeAll($user->id, $current);
        $this->metrics->increment('doxland_web_sessions_total', ['result' => 'revoked'], $count);

        return Respond::json(['revoked' => $count]);
    }

    public function revokeAll(Request $request): Response
    {
        $user = CurrentUser::of($request);
        $count = $this->sessions->revokeAll($user->id);
        $this->authenticator->logout($request);
        $this->metrics->increment('doxland_web_sessions_total', ['result' => 'revoked'], $count);

        return Respond::noContent();
    }

    public function password(Request $request): Response
    {
        $user = CurrentUser::of($request);
        $body = Body::object($request, ['current_password_proof', 'new_password_proof', 'vault_wrap']);
        foreach (['current_password_proof', 'new_password_proof', 'vault_wrap'] as $field) {
            if (! is_string($body[$field] ?? null)) {
                throw ApiError::field($field, 'required');
            }
        }
        $current = AccountKeys::proof($body['current_password_proof']);
        $fresh = AccountKeys::proof($body['new_password_proof']);
        $wrap = AccountKeys::vaultWrap($body['vault_wrap']);
        $invalid = array_filter(['current_password_proof' => $current, 'new_password_proof' => $fresh, 'vault_wrap' => $wrap], static fn (?string $value): bool => $value === null);
        if ($invalid !== []) {
            throw ApiError::invalid(array_map(static fn (): array => ['invalid'], $invalid));
        }
        [$outcome, $blocked] = $this->change->change($user, CurrentUser::sessionId($request), $current, $fresh, $wrap);

        return match ($outcome) {
            PasswordChange::CHANGED => $this->changed($request),
            PasswordChange::THROTTLED => throw ApiError::rateLimited($blocked),
            PasswordChange::LEGACY => throw ApiError::forbidden('forbidden', 'legacy_account'),
            PasswordChange::WRONG_CURRENT => throw ApiError::field('current_password_proof', 'invalid'),
            PasswordChange::UNCHANGED => throw ApiError::field('new_password_proof', 'unchanged'),
            default => throw new ApiError(412, 'precondition_failed'),
        };
    }

    private function changed(Request $request): Response
    {
        $request->session()->regenerate(true);

        return Respond::noContent();
    }

    public function keyringWrap(Request $request): JsonResponse
    {
        $user = CurrentUser::of($request);
        $wrap = $this->keys->wrapOf($user);
        $this->metrics->increment('doxland_web_social_total', ['action' => 'keyring_wrap', 'result' => $wrap === null ? 'none' : 'sent']);

        return Respond::secret(['wrap' => $wrap]);
    }
}
