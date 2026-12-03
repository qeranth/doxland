<?php

declare(strict_types=1);

namespace App\Auth;

use App\Models\User;
use App\Seal\Purpose;
use App\Seal\Seals;
use Illuminate\Support\Facades\DB;

final readonly class Bans
{
    public function __construct(private Seals $seals) {}

    public function ban(string $userId, string $adminId, string $reason): bool
    {
        return DB::transaction(function () use ($userId, $adminId, $reason): bool {
            $row = DB::selectOne('SELECT ban_v FROM users WHERE id = ? AND banned_at IS NULL FOR UPDATE', [$userId]);
            $current = is_object($row) ? ($row->ban_v ?? null) : null;
            if (! is_int($current)) {
                return false;
            }
            $version = $current + 1;
            $sealed = $this->seals->seal(Purpose::BanReason, $userId, $userId, $version, $reason);

            return DB::update(
                <<<'SQL'
                    UPDATE users
                    SET banned_at = now(), banned_by = ?, ban_reason = NULL, ban_reason_sealed = decode(?, 'hex'), ban_v = ?, updated_at = now()
                    WHERE id = ? AND banned_at IS NULL
                    SQL,
                [$adminId, bin2hex($sealed), $version, $userId],
            ) === 1;
        });
    }

    public function unban(string $userId): bool
    {
        return DB::update(
            <<<'SQL'
                UPDATE users
                SET banned_at = NULL, banned_by = NULL, ban_reason = NULL, ban_reason_sealed = NULL, updated_at = now()
                WHERE id = ? AND banned_at IS NOT NULL
                SQL,
            [$userId],
        ) === 1;
    }

    public function reasonOf(User $user): ?string
    {
        if (! $user->isBanned()) {
            return null;
        }
        $row = DB::selectOne('SELECT ban_reason, ban_reason_sealed, ban_v FROM users WHERE id = ?', [$user->id]);
        if (! is_object($row)) {
            return null;
        }
        $plain = $row->ban_reason ?? null;
        if (is_string($plain)) {
            return $plain;
        }
        $version = $row->ban_v ?? null;

        return is_int($version) ? $this->seals->tryOpen(Purpose::BanReason, $user->id, $user->id, $version, $row->ban_reason_sealed ?? null) : null;
    }
}
