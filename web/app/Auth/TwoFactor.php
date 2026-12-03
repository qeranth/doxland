<?php

declare(strict_types=1);

namespace App\Auth;

use App\Auth\WebAuthn\PasskeyChallenges;
use App\Auth\WebAuthn\PasskeyFailure;
use App\Auth\WebAuthn\PasskeyStore;
use App\Auth\WebAuthn\Verifier;
use App\Models\User;
use App\Seal\Purpose;
use App\Seal\Seals;
use App\Seal\Tags;
use Carbon\CarbonImmutable;
use Illuminate\Contracts\Encryption\DecryptException;
use Illuminate\Contracts\Session\Session;
use Illuminate\Support\Facades\Crypt;
use Illuminate\Support\Facades\DB;

final class TwoFactor
{
    public function __construct(
        private readonly PasskeyStore $passkeys,
        private readonly Seals $seals,
        private readonly Tags $tags,
    ) {}

    public function state(User $user): TwoFactorState
    {
        $row = DB::selectOne('SELECT confirmed_at IS NOT NULL AS confirmed FROM user_totp WHERE user_id = ?', [$user->id]);
        if (! is_object($row)) {
            return TwoFactorState::Off;
        }

        return ($row->confirmed ?? false) === true ? TwoFactorState::On : TwoFactorState::Pending;
    }

    public function isOn(User $user): bool
    {
        return $this->hasTotp($user) || $this->passkeys->hasActive($user->id);
    }

    public function hasTotp(User $user): bool
    {
        return $this->state($user) === TwoFactorState::On;
    }

    public function canRemoveTotp(User $user): bool
    {
        return ! $user->isStaff() || $this->passkeys->hasActive($user->id);
    }

    public function canRemovePasskey(User $user, string $passkeyId): bool
    {
        if (! $user->isStaff() || $this->hasTotp($user)) {
            return true;
        }
        foreach ($this->passkeys->active($user) as $passkey) {
            if ($passkey->id !== $passkeyId) {
                return true;
            }
        }

        return false;
    }

    /** @return list<string>|null */
    public function issueCodesIfFirstFactor(User $user, bool $wasOn): ?array
    {
        if ($wasOn || ! $this->isOn($user)) {
            return null;
        }

        return DB::transaction(fn (): array => $this->replaceRecoveryCodes($user));
    }

    public function dropCodesIfNoFactor(User $user): void
    {
        if (! $this->isOn($user)) {
            DB::delete('DELETE FROM user_recovery_codes WHERE user_id = ?', [$user->id]);
        }
    }

    public function verifyStepUp(Session $session, User $user, string $form, ?string $code, ?string $passkeyResponse, Verifier $verifier): bool
    {
        if (($code === null || $code === '') === ($passkeyResponse === null || $passkeyResponse === '')) {
            return false;
        }
        if ($passkeyResponse !== null && $passkeyResponse !== '') {
            if (! in_array($form, PasskeyChallenges::STEP_UP_FORMS, true)) {
                return false;
            }
            try {
                $assertion = $verifier->assert($session, 'step_up:'.$form, $passkeyResponse, $user);
            } catch (PasskeyFailure) {
                return false;
            }

            return $assertion->user->id === $user->id;
        }

        return $this->verifyAny($user, (string) $code, CarbonImmutable::now()->getTimestamp());
    }

    public function begin(User $user): bool
    {
        return DB::transaction(function () use ($user): bool {
            $row = DB::selectOne('SELECT confirmed_at IS NOT NULL AS confirmed, secret_v FROM user_totp WHERE user_id = ? FOR UPDATE', [$user->id]);
            if (is_object($row) && ($row->confirmed ?? false) === true) {
                return false;
            }
            $version = is_object($row) && is_int($row->secret_v ?? null) ? $row->secret_v + 1 : 1;
            $sealed = bin2hex($this->seals->seal(Purpose::TotpSecret, $user->id, $user->id, $version, Totp::generateSecret()));

            return DB::affectingStatement(
                <<<'SQL'
                    INSERT INTO user_totp (user_id, secret_sealed, secret_v) VALUES (?, decode(?, 'hex'), ?)
                    ON CONFLICT (user_id) DO UPDATE
                        SET secret_sealed = EXCLUDED.secret_sealed, secret_v = EXCLUDED.secret_v, secret_encrypted = NULL,
                            last_used_step = NULL, updated_at = now()
                        WHERE user_totp.confirmed_at IS NULL
                    SQL,
                [$user->id, $sealed, $version],
            ) === 1;
        });
    }

    public function pendingSecret(User $user): ?string
    {
        $row = DB::selectOne('SELECT secret_sealed, secret_v, secret_encrypted FROM user_totp WHERE user_id = ? AND confirmed_at IS NULL', [$user->id]);

        return is_object($row) ? $this->secretOf($user, $row) : null;
    }

    /** @return list<string>|null */
    public function confirm(User $user, string $code, int $now): ?array
    {
        return DB::transaction(function () use ($user, $code, $now): ?array {
            $row = DB::selectOne(
                'SELECT secret_sealed, secret_v, secret_encrypted FROM user_totp WHERE user_id = ? AND confirmed_at IS NULL FOR UPDATE',
                [$user->id],
            );
            $secret = is_object($row) ? $this->secretOf($user, $row) : null;
            if ($secret === null) {
                return null;
            }
            $step = Totp::verify($secret, str_replace(' ', '', $code), $now, null);
            if ($step === null) {
                return null;
            }
            $hadPasskey = $this->passkeys->hasActive($user->id);
            DB::update(
                'UPDATE user_totp SET confirmed_at = now(), last_used_step = ?, updated_at = now() WHERE user_id = ?',
                [$step, $user->id],
            );

            return $hadPasskey ? [] : $this->replaceRecoveryCodes($user);
        });
    }

    public function verifyTotp(User $user, string $code, int $now): bool
    {
        $row = DB::selectOne(
            'SELECT secret_sealed, secret_v, secret_encrypted, last_used_step FROM user_totp WHERE user_id = ? AND confirmed_at IS NOT NULL',
            [$user->id],
        );
        if (! is_object($row)) {
            return false;
        }
        $secret = $this->secretOf($user, $row);
        $last = $row->last_used_step ?? null;
        if ($secret === null) {
            return false;
        }
        $step = Totp::verify($secret, $code, $now, is_int($last) ? $last : null);
        if ($step === null) {
            return false;
        }

        return DB::update(
            <<<'SQL'
                UPDATE user_totp SET last_used_step = ?, updated_at = now()
                WHERE user_id = ? AND confirmed_at IS NOT NULL AND (last_used_step IS NULL OR last_used_step < ?)
                SQL,
            [$step, $user->id, $step],
        ) === 1;
    }

    public function useRecoveryCode(User $user, string $input): bool
    {
        $normalised = RecoveryCodes::normalise($input);
        if ($normalised === null || ! $this->isOn($user)) {
            return false;
        }

        return DB::update(
            <<<'SQL'
                UPDATE user_recovery_codes SET used_at = now()
                WHERE user_id = ? AND used_at IS NULL
                  AND ((scheme = 2 AND code_hash = decode(?, 'hex')) OR (scheme = 1 AND code_hash = decode(?, 'hex')))
                SQL,
            [$user->id, bin2hex($this->tags->recoveryCode($user->id, $normalised)), RecoveryCodes::hashHex($normalised)],
        ) === 1;
    }

    public function verifyAny(User $user, string $input, int $now): bool
    {
        $code = str_replace(' ', '', $input);
        if (preg_match('/\A[0-9]{6}\z/', $code) === 1) {
            return $this->verifyTotp($user, $code, $now);
        }

        return $this->useRecoveryCode($user, $input);
    }

    public function disable(User $user): void
    {
        DB::transaction(function () use ($user): void {
            DB::delete('DELETE FROM user_totp WHERE user_id = ?', [$user->id]);
            if (! $this->passkeys->hasActive($user->id)) {
                DB::delete('DELETE FROM user_recovery_codes WHERE user_id = ?', [$user->id]);
            }
        });
    }

    /** @return list<string>|null */
    public function regenerateRecoveryCodes(User $user): ?array
    {
        return DB::transaction(function () use ($user): ?array {
            DB::select('SELECT 1 FROM users WHERE id = ? FOR UPDATE', [$user->id]);
            if (! $this->isOn($user)) {
                return null;
            }

            return $this->replaceRecoveryCodes($user);
        });
    }

    public function remainingRecoveryCodes(User $user): int
    {
        $row = DB::selectOne('SELECT count(*) AS n FROM user_recovery_codes WHERE user_id = ? AND used_at IS NULL', [$user->id]);
        $count = is_object($row) ? ($row->n ?? 0) : 0;

        return is_int($count) ? $count : 0;
    }

    /** @return list<string> */
    private function replaceRecoveryCodes(User $user): array
    {
        DB::delete('DELETE FROM user_recovery_codes WHERE user_id = ?', [$user->id]);
        $codes = RecoveryCodes::generate();
        foreach ($codes as $code) {
            DB::insert(
                "INSERT INTO user_recovery_codes (user_id, code_hash, scheme) VALUES (?, decode(?, 'hex'), 2)",
                [$user->id, bin2hex($this->tags->recoveryCode($user->id, (string) RecoveryCodes::normalise($code)))],
            );
        }

        return $codes;
    }

    private function secretOf(User $user, object $row): ?string
    {
        $version = $row->secret_v ?? null;
        $sealed = $row->secret_sealed ?? null;
        if ($sealed !== null && is_int($version)) {
            $secret = $this->seals->tryOpen(Purpose::TotpSecret, $user->id, $user->id, $version, $sealed);

            return $secret !== null && Base32::decode($secret) !== null ? $secret : null;
        }

        return $this->decrypt($row->secret_encrypted ?? null);
    }

    private function decrypt(mixed $encrypted): ?string
    {
        if (! is_string($encrypted)) {
            return null;
        }
        try {
            $secret = Crypt::decryptString($encrypted);
        } catch (DecryptException) {
            return null;
        }

        return Base32::decode($secret) === null ? null : $secret;
    }
}
