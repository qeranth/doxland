<?php

declare(strict_types=1);

namespace App\Auth\WebAuthn;

use App\Models\User;
use App\Seal\Purpose;
use App\Seal\Seals;
use Carbon\CarbonImmutable;
use DateTimeZone;
use Illuminate\Database\QueryException;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Str;

final readonly class PasskeyStore
{
    public function __construct(private Seals $seals) {}

    private const COLUMNS = <<<'SQL'
        id::text AS id, user_id::text AS user_id, encode(credential_id, 'hex') AS credential_id,
        encode(public_key, 'hex') AS public_key, algorithm, sign_count, backup_eligible, backup_state,
        discoverable, passwordless, array_to_json(transports)::text AS transports, name, encode(name_sealed, 'hex') AS name_sealed,
        to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.US"Z"') AS created_at,
        to_char(last_used_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.US"Z"') AS last_used_at,
        to_char(suspended_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.US"Z"') AS suspended_at
        SQL;

    public function handle(User $user): string
    {
        $candidate = random_bytes(32);
        DB::update(
            "UPDATE users SET webauthn_handle = decode(?, 'hex') WHERE id = ? AND webauthn_handle IS NULL",
            [bin2hex($candidate), $user->id],
        );
        $row = DB::selectOne("SELECT encode(webauthn_handle, 'hex') AS handle FROM users WHERE id = ?", [$user->id]);
        $hex = is_object($row) ? ($row->handle ?? null) : null;
        if (! is_string($hex) || preg_match('/\A[0-9a-f]{64}\z/', $hex) !== 1) {
            throw new PasskeyFailure('user_handle');
        }

        return (string) hex2bin($hex);
    }

    public function userByHandle(string $handle): ?User
    {
        if (mb_strlen($handle, '8bit') !== 32) {
            return null;
        }
        $row = DB::selectOne("SELECT id::text AS id FROM users WHERE webauthn_handle = decode(?, 'hex')", [bin2hex($handle)]);
        $id = is_object($row) ? ($row->id ?? null) : null;
        $user = is_string($id) ? User::query()->find($id) : null;

        return $user instanceof User ? $user : null;
    }

    public function storedHandle(string $userId): ?string
    {
        $row = DB::selectOne("SELECT encode(webauthn_handle, 'hex') AS handle FROM users WHERE id = ?", [$userId]);
        $hex = is_object($row) ? ($row->handle ?? null) : null;

        return is_string($hex) && preg_match('/\A[0-9a-f]{64}\z/', $hex) === 1 ? (string) hex2bin($hex) : null;
    }

    /** @return list<Passkey> */
    public function forUser(User $user): array
    {
        $rows = DB::select('SELECT '.self::COLUMNS.' FROM user_passkeys WHERE user_id = ? ORDER BY created_at DESC, id DESC LIMIT 32', [$user->id]);

        return array_values(array_filter(array_map($this->row(...), $rows)));
    }

    /** @return list<Passkey> */
    public function active(User $user): array
    {
        return array_values(array_filter($this->forUser($user), static fn (Passkey $passkey): bool => ! $passkey->suspended()));
    }

    public function count(User $user): int
    {
        $row = DB::selectOne('SELECT count(*) AS n FROM user_passkeys WHERE user_id = ?', [$user->id]);
        $count = is_object($row) ? ($row->n ?? 0) : 0;

        return is_int($count) ? $count : 0;
    }

    public function hasActive(string $userId): bool
    {
        $row = DB::selectOne('SELECT EXISTS (SELECT 1 FROM user_passkeys WHERE user_id = ? AND suspended_at IS NULL) AS present', [$userId]);

        return is_object($row) && ($row->present ?? false) === true;
    }

    public function find(string $credentialId): ?Passkey
    {
        if (mb_strlen($credentialId, '8bit') < 16 || mb_strlen($credentialId, '8bit') > 1023) {
            return null;
        }

        return $this->row(DB::selectOne('SELECT '.self::COLUMNS." FROM user_passkeys WHERE credential_id = decode(?, 'hex')", [bin2hex($credentialId)]));
    }

    public function get(User $user, string $id): ?Passkey
    {
        return $this->row(DB::selectOne('SELECT '.self::COLUMNS.' FROM user_passkeys WHERE user_id = ? AND id = CAST(? AS uuid)', [$user->id, $id]));
    }

    /** @param list<string> $transports */
    public function create(
        User $user,
        string $credentialId,
        string $publicKey,
        int $algorithm,
        int $signCount,
        bool $backupEligible,
        bool $backupState,
        bool $discoverable,
        bool $passwordless,
        array $transports,
        string $name,
    ): ?string {
        return DB::transaction(function () use ($user, $credentialId, $publicKey, $algorithm, $signCount, $backupEligible, $backupState, $discoverable, $passwordless, $transports, $name): ?string {
            DB::select('SELECT 1 FROM users WHERE id = ? FOR UPDATE', [$user->id]);
            $row = DB::selectOne('SELECT count(*) AS n FROM user_passkeys WHERE user_id = ?', [$user->id]);
            $count = is_object($row) ? ($row->n ?? 0) : 0;
            if (! is_int($count) || $count >= Passkey::MAX_PER_USER) {
                throw new PasskeyFailure('passkey_limit');
            }
            $id = mb_strtolower((string) Str::uuid7());
            $sealed = $this->seals->seal(Purpose::PasskeyName, $user->id, $id, 0, $name);
            try {
                $inserted = DB::selectOne(
                    <<<'SQL'
                        INSERT INTO user_passkeys (id, user_id, credential_id, public_key, algorithm, sign_count, backup_eligible, backup_state, discoverable, passwordless, transports, name_sealed)
                        VALUES (?, ?, decode(?, 'hex'), decode(?, 'hex'), ?, ?, ?, ?, ?, ?, CAST(? AS text[]), decode(?, 'hex'))
                        ON CONFLICT (credential_id) DO NOTHING
                        RETURNING id::text AS id
                        SQL,
                    [
                        $id, $user->id, bin2hex($credentialId), bin2hex($publicKey), $algorithm, $signCount,
                        $backupEligible, $backupState, $discoverable, $passwordless,
                        '{'.implode(',', $transports).'}', bin2hex($sealed),
                    ],
                );
            } catch (QueryException) {
                throw new PasskeyFailure('store');
            }
            $id = is_object($inserted) ? ($inserted->id ?? null) : null;

            return is_string($id) ? $id : null;
        });
    }

    public function rename(User $user, string $id, string $name): bool
    {
        if (preg_match('/\A[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\z/', $id) !== 1) {
            return false;
        }
        $sealed = $this->seals->seal(Purpose::PasskeyName, $user->id, $id, 0, $name);

        return DB::update(
            "UPDATE user_passkeys SET name = NULL, name_sealed = decode(?, 'hex') WHERE user_id = ? AND id = CAST(? AS uuid)",
            [bin2hex($sealed), $user->id, $id],
        ) === 1;
    }

    public function setPasswordless(User $user, string $id, bool $passwordless): bool
    {
        return DB::update(
            'UPDATE user_passkeys SET passwordless = ? WHERE user_id = ? AND id = CAST(? AS uuid) AND (discoverable OR NOT ?) AND suspended_at IS NULL',
            [$passwordless, $user->id, $id, $passwordless],
        ) === 1;
    }

    public function delete(User $user, string $id): bool
    {
        return DB::delete('DELETE FROM user_passkeys WHERE user_id = ? AND id = CAST(? AS uuid)', [$user->id, $id]) === 1;
    }

    public function suspend(string $id): void
    {
        DB::update('UPDATE user_passkeys SET suspended_at = now() WHERE id = CAST(? AS uuid) AND suspended_at IS NULL', [$id]);
    }

    public function recordUse(Passkey $passkey, int $signCount, bool $backupState): bool
    {
        return DB::update(
            <<<'SQL'
                UPDATE user_passkeys
                SET sign_count = ?, backup_state = ?, last_used_at = now()
                WHERE id = CAST(? AS uuid) AND suspended_at IS NULL AND sign_count = ?
                SQL,
            [$signCount, $backupState, $passkey->id, $passkey->signCount],
        ) === 1;
    }

    private function row(mixed $row): ?Passkey
    {
        if (! is_object($row)) {
            return null;
        }
        $data = get_object_vars($row);
        $data['name'] = $this->name($data);
        $transports = json_decode(is_string($data['transports'] ?? null) ? $data['transports'] : '[]', true);
        $credential = is_string($data['credential_id'] ?? null) ? hex2bin($data['credential_id']) : false;
        $key = is_string($data['public_key'] ?? null) ? hex2bin($data['public_key']) : false;
        $time = static function (mixed $value): ?CarbonImmutable {
            if (! is_string($value)) {
                return null;
            }
            $parsed = CarbonImmutable::createFromFormat('Y-m-d\TH:i:s.u\Z', $value, new DateTimeZone('UTC'));

            return $parsed instanceof CarbonImmutable ? $parsed : null;
        };
        $created = $time($data['created_at'] ?? null);
        if (! is_string($data['id'] ?? null) || ! is_string($data['user_id'] ?? null) || ! is_string($credential) || ! is_string($key)
            || ! is_int($data['algorithm'] ?? null) || ! is_int($data['sign_count'] ?? null) || ! is_array($transports)
            || ! is_string($data['name']) || $created === null) {
            return null;
        }

        return new Passkey(
            id: $data['id'],
            userId: $data['user_id'],
            credentialId: $credential,
            publicKey: $key,
            algorithm: $data['algorithm'],
            signCount: $data['sign_count'],
            backupEligible: ($data['backup_eligible'] ?? null) === true,
            backedUp: ($data['backup_state'] ?? null) === true,
            discoverable: ($data['discoverable'] ?? null) === true,
            passwordless: ($data['passwordless'] ?? null) === true,
            transports: array_values(array_filter($transports, static fn (mixed $value): bool => is_string($value) && in_array($value, Passkey::TRANSPORTS, true))),
            name: $data['name'],
            createdAt: $created,
            lastUsedAt: $time($data['last_used_at'] ?? null),
            suspendedAt: $time($data['suspended_at'] ?? null),
        );
    }

    /** @param array<array-key, mixed> $data */
    private function name(array $data): string
    {
        $plain = $data['name'];
        if (is_string($plain)) {
            return $plain;
        }
        $sealed = $data['name_sealed'] ?? null;
        $userId = $data['user_id'] ?? null;
        $id = $data['id'] ?? null;
        if (! is_string($sealed) || ! is_string($userId) || ! is_string($id) || preg_match('/\A(?:[0-9a-f]{2})+\z/', $sealed) !== 1) {
            return '';
        }

        return $this->seals->tryOpen(Purpose::PasskeyName, $userId, $id, 0, (string) hex2bin($sealed)) ?? '';
    }
}
