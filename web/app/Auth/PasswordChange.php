<?php

declare(strict_types=1);

namespace App\Auth;

use App\Models\User;
use Carbon\CarbonImmutable;
use Illuminate\Support\Facades\DB;
use SensitiveParameter;

final readonly class PasswordChange
{
    public const CHANGED = 'changed';

    public const THROTTLED = 'throttled';

    public const LEGACY = 'legacy';

    public const KEYS_REQUIRED = 'keys_required';

    public const WRONG_CURRENT = 'wrong_current';

    public const UNCHANGED = 'unchanged';

    public const RACED = 'raced';

    public const OUTCOMES = [self::CHANGED, self::THROTTLED, self::LEGACY, self::KEYS_REQUIRED, self::WRONG_CURRENT, self::UNCHANGED, self::RACED];

    public function __construct(
        private SessionRegistry $sessions,
        private Throttle $throttle,
        private AccountKeys $keys,
    ) {}

    /** @return array{0: value-of<self::OUTCOMES>, 1: int} */
    public function change(User $user, ?string $currentSession, #[SensitiveParameter] ?string $current, #[SensitiveParameter] ?string $fresh, ?string $wrap): array
    {
        $blocked = $this->throttle->attempt(ThrottleRule::PasswordChange, $user->id);
        if ($blocked > 0) {
            return [self::THROTTLED, $blocked];
        }
        if (! $user->usesAccountKeys()) {
            return [self::LEGACY, 0];
        }
        if ($fresh === null || $wrap === null) {
            $this->keys->dummy($current);

            return [self::KEYS_REQUIRED, 0];
        }
        if (! $this->keys->matches($user, $current)) {
            return [self::WRONG_CURRENT, 0];
        }
        if ($current !== null && hash_equals($current, $fresh)) {
            return [self::UNCHANGED, 0];
        }
        $vault = $user->vault_v;
        $changed = DB::transaction(function () use ($user, $fresh, $wrap, $vault, $currentSession): bool {
            $updated = DB::update(
                <<<'SQL'
                    UPDATE users
                    SET auth_verifier = decode(?, 'hex'), vault_wrap_sealed = decode(?, 'hex'), vault_v = ?, password_changed_at = ?, updated_at = now()
                    WHERE id = ? AND auth_scheme = 2 AND vault_v = ?
                    SQL,
                [bin2hex($this->keys->verifier($user->id, $fresh)), bin2hex($this->keys->sealWrap($user->id, $vault + 1, $wrap)), $vault + 1, CarbonImmutable::now(), $user->id, $vault],
            ) === 1;
            if ($updated) {
                $this->sessions->revokeAll($user->id, $currentSession);
            }

            return $updated;
        });

        return [$changed ? self::CHANGED : self::RACED, 0];
    }
}
