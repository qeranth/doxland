<?php

declare(strict_types=1);

namespace App\Auth\WebAuthn;

use App\Auth\Throttle;
use App\Auth\ThrottleRule;
use App\Auth\TwoFactor;
use App\Models\User;
use App\Support\Metrics;
use App\View\JsonScript;
use Illuminate\Contracts\Session\Session;
use Illuminate\Support\Facades\Log;
use Illuminate\Support\HtmlString;

final readonly class Passkeys
{
    public function __construct(
        private PasskeyStore $store,
        private PasskeyChallenges $challenges,
        private Verifier $verifier,
        private TwoFactor $twoFactor,
        private Throttle $throttle,
        private Metrics $metrics,
    ) {}

    public function available(): bool
    {
        return RelyingParty::available();
    }

    public function creationIsland(Session $session, User $user): HtmlString
    {
        return JsonScript::encode(PasskeyOptions::creation(
            $user,
            $this->store->handle($user),
            $this->challenges->issue($session, ['register']),
            $this->store->forUser($user),
        ));
    }

    /** @param list<string> $purposes */
    public function requestIsland(Session $session, array $purposes, ?User $user): HtmlString
    {
        return JsonScript::encode(PasskeyOptions::request(
            $this->challenges->issue($session, $purposes),
            $user === null ? [] : $this->store->active($user),
        ));
    }

    /** @return array{passkey: Passkey, codes: list<string>|null} */
    public function register(Session $session, User $user, string $response, string $name, bool $passwordless): array
    {
        $blocked = $this->throttle->attempt(ThrottleRule::PasskeyRegister, $user->id);
        if ($blocked > 0) {
            $this->count('register', 'throttled');

            throw new PasskeyFailure('throttled');
        }
        try {
            $this->store->handle($user);
            $registration = $this->verifier->register($session, $user, $response, $passwordless);
            $wasOn = $this->twoFactor->isOn($user);
            $id = $this->store->create(
                $user,
                $registration->credentialId,
                $registration->publicKey,
                $registration->algorithm,
                $registration->signCount,
                $registration->backupEligible,
                $registration->backupState,
                $registration->discoverable,
                $passwordless && $registration->discoverable,
                $registration->transports,
                $name,
            );
            $passkey = $id === null ? null : $this->store->get($user, $id);
            if ($passkey === null) {
                throw new PasskeyFailure('credential_taken');
            }
        } catch (PasskeyFailure $failure) {
            $this->failed('register', $failure, $user->id);

            throw $failure;
        }
        $codes = $this->twoFactor->issueCodesIfFirstFactor($user, $wasOn);
        $this->count('register', 'ok');
        Log::info('passkey registered', ['event' => 'passkey_registered']);

        return ['passkey' => $passkey, 'codes' => $codes];
    }

    public function assert(Session $session, string $ceremony, string $purpose, string $response, ?User $user): Assertion
    {
        try {
            $assertion = $this->verifier->assert($session, $purpose, $response, $user);
        } catch (PasskeyFailure $failure) {
            $this->failed($ceremony, $failure, $user?->id);

            throw $failure;
        }
        $this->count($ceremony, 'ok');

        return $assertion;
    }

    public function rename(User $user, string $id, string $name): bool
    {
        $done = $this->store->rename($user, $id, $name);
        if ($done) {
            Log::info('passkey renamed', ['event' => 'passkey_renamed']);
        }

        return $done;
    }

    public function delete(User $user, string $id): bool
    {
        $done = $this->store->delete($user, $id);
        if ($done) {
            $this->twoFactor->dropCodesIfNoFactor($user);
            Log::info('passkey deleted', ['event' => 'passkey_deleted']);
        }

        return $done;
    }

    public function count(string $ceremony, string $result): void
    {
        $this->metrics->increment('doxland_web_passkey_total', ['ceremony' => $ceremony, 'result' => $result]);
    }

    private function failed(string $ceremony, PasskeyFailure $failure, ?string $userId): void
    {
        $result = match (true) {
            $failure->suspended() => 'suspended',
            $failure->reason === 'throttled' => 'throttled',
            $failure->reason === 'passkey_limit' => 'limit',
            default => 'failed',
        };
        $this->count($ceremony, $result);
        $context = ['event' => 'passkey_failed', 'ceremony' => $ceremony, 'code' => $failure->reason];
        if ($userId !== null) {
            $context['user_id'] = $userId;
        }
        Log::info('passkey ceremony failed', $context);
    }
}
