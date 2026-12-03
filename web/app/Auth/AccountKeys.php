<?php

declare(strict_types=1);

namespace App\Auth;

use App\Keyd\Domain;
use App\Models\User;
use App\Seal\ObjectKeys;
use App\Seal\Purpose;
use App\Seal\Seals;
use App\Seal\Tags;
use Illuminate\Support\Facades\DB;
use SensitiveParameter;

final readonly class AccountKeys
{
    public const PROOF = '/\A[A-Za-z0-9_-]{43}\z/';

    public const WRAP = '/\A[A-Za-z0-9_-]{87}\z/';

    public const WRAP_BYTES = 65;

    public const WRAP_MAGIC = "AKV1\x01";

    public function __construct(
        private Tags $tags,
        private Seals $seals,
    ) {}

    public static function proof(#[SensitiveParameter] mixed $value): ?string
    {
        if (! is_string($value) || preg_match(self::PROOF, $value) !== 1) {
            return null;
        }
        $bytes = base64_decode(strtr($value, '-_', '+/'), true);
        if (! is_string($bytes) || mb_strlen($bytes, '8bit') !== 32 || self::encode($bytes) !== $value) {
            return null;
        }

        return $bytes;
    }

    public static function vaultWrap(mixed $value): ?string
    {
        if (! is_string($value) || preg_match(self::WRAP, $value) !== 1) {
            return null;
        }
        $bytes = base64_decode(strtr($value, '-_', '+/'), true);
        if (! is_string($bytes) || mb_strlen($bytes, '8bit') !== self::WRAP_BYTES || ! str_starts_with($bytes, self::WRAP_MAGIC)
            || self::encode($bytes) !== $value) {
            return null;
        }

        return $bytes;
    }

    public static function encode(string $bytes): string
    {
        return rtrim(strtr(base64_encode($bytes), '+/', '-_'), '=');
    }

    public function matches(User $user, #[SensitiveParameter] ?string $authKey): bool
    {
        if (! $user->usesAccountKeys() || $authKey === null) {
            $this->tags->verifier(Tags::DUMMY_USER, $authKey ?? str_repeat("\0", 32));

            return false;
        }
        $stored = $this->storedVerifier($user->id);
        $computed = $this->tags->verifier($user->id, $authKey);

        return $stored !== null && hash_equals($stored, $computed);
    }

    public function dummy(#[SensitiveParameter] ?string $authKey): void
    {
        $this->tags->verifier(Tags::DUMMY_USER, $authKey ?? str_repeat("\0", 32));
    }

    public function verifier(string $userId, #[SensitiveParameter] string $authKey): string
    {
        return $this->tags->verifier($userId, $authKey);
    }

    public function sealWrap(string $userId, int $version, string $wrap): string
    {
        return $this->seals->seal(Purpose::VaultWrap, $userId, $userId, $version, $wrap);
    }

    public function wrapOf(User $user): ?string
    {
        if (! $user->usesAccountKeys()) {
            return null;
        }
        $row = DB::selectOne('SELECT vault_wrap_sealed, vault_v FROM users WHERE id = ? AND auth_scheme = 2', [$user->id]);
        if (! is_object($row) || ! is_int($row->vault_v ?? null)) {
            return null;
        }
        $wrap = $this->seals->tryOpen(Purpose::VaultWrap, $user->id, $user->id, $row->vault_v, $row->vault_wrap_sealed ?? null);

        return $wrap !== null && str_starts_with($wrap, self::WRAP_MAGIC) ? self::encode($wrap) : null;
    }

    public function ensureUserKey(string $userId): void
    {
        $this->seals->keys()->findOrCreate(Domain::User, $userId);
    }

    public function keys(): ObjectKeys
    {
        return $this->seals->keys();
    }

    private function storedVerifier(string $userId): ?string
    {
        $row = DB::selectOne('SELECT auth_verifier FROM users WHERE id = ? AND auth_scheme = 2', [$userId]);
        $bytes = is_object($row) ? ObjectKeys::bytes($row->auth_verifier ?? null) : null;

        return $bytes !== null && mb_strlen($bytes, '8bit') === 32 ? $bytes : null;
    }
}
