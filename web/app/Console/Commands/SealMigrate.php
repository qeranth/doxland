<?php

declare(strict_types=1);

namespace App\Console\Commands;

use App\Auth\UserAgentSummary;
use App\Seal\Purpose;
use App\Seal\Seals;
use App\Seal\Tags;
use Illuminate\Console\Command;
use Illuminate\Contracts\Encryption\DecryptException;
use Illuminate\Support\Facades\Crypt;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Log;

final class SealMigrate extends Command
{
    public const BATCH = 100;

    protected $signature = 'doxland:seal-migrate';

    protected $description = 'Seal the plaintext web columns written before round 6 (TOTP secrets, ban reasons, passkey names, device summaries, login attempt names)';

    public function handle(Seals $seals, Tags $tags): int
    {
        $counts = [
            'totp' => $this->totp($seals),
            'bans' => $this->bans($seals),
            'passkeys' => $this->passkeys($seals),
            'sessions' => $this->sessions($seals),
            'attempts' => $this->attempts($tags),
        ];
        $remaining = self::remaining();
        Log::info('web columns sealed', ['event' => 'seal_migrate', 'remaining' => array_sum($remaining)] + $counts);
        foreach ($remaining as $table => $left) {
            $this->line($table.': '.$counts[$table].' sealed, '.$left.' left');
        }

        return self::SUCCESS;
    }

    /** @return array{totp: int, bans: int, passkeys: int, sessions: int, attempts: int} */
    public static function remaining(): array
    {
        $count = static function (string $sql): int {
            $row = DB::selectOne($sql);
            $value = is_object($row) ? ($row->n ?? 0) : 0;

            return is_int($value) ? $value : 0;
        };

        return [
            'totp' => $count('SELECT count(*) AS n FROM user_totp WHERE secret_encrypted IS NOT NULL'),
            'bans' => $count('SELECT count(*) AS n FROM users WHERE ban_reason IS NOT NULL'),
            'passkeys' => $count('SELECT count(*) AS n FROM user_passkeys WHERE name IS NOT NULL'),
            'sessions' => $count("SELECT count(*) AS n FROM user_sessions WHERE user_agent <> ''"),
            'attempts' => $count('SELECT count(*) AS n FROM login_attempts WHERE username IS NOT NULL OR ip_hash IS NOT NULL'),
        ];
    }

    private function totp(Seals $seals): int
    {
        $done = 0;
        foreach (DB::select('SELECT user_id::text AS user_id FROM user_totp WHERE secret_encrypted IS NOT NULL ORDER BY user_id LIMIT ?', [self::BATCH]) as $row) {
            $userId = is_object($row) ? ($row->user_id ?? null) : null;
            if (! is_string($userId)) {
                continue;
            }
            $done += DB::transaction(static function () use ($seals, $userId): int {
                $current = DB::selectOne('SELECT secret_encrypted, secret_v FROM user_totp WHERE user_id = ? AND secret_encrypted IS NOT NULL FOR UPDATE', [$userId]);
                $encrypted = is_object($current) ? ($current->secret_encrypted ?? null) : null;
                $version = is_object($current) ? ($current->secret_v ?? null) : null;
                if (! is_string($encrypted) || ! is_int($version)) {
                    return 0;
                }
                try {
                    $secret = Crypt::decryptString($encrypted);
                } catch (DecryptException) {
                    return DB::delete('DELETE FROM user_totp WHERE user_id = ? AND confirmed_at IS NULL', [$userId]);
                }
                $sealed = $seals->seal(Purpose::TotpSecret, $userId, $userId, $version + 1, $secret);

                return DB::update(
                    "UPDATE user_totp SET secret_sealed = decode(?, 'hex'), secret_v = ?, secret_encrypted = NULL, updated_at = now() WHERE user_id = ? AND secret_v = ?",
                    [bin2hex($sealed), $version + 1, $userId, $version],
                );
            });
        }

        return $done;
    }

    private function bans(Seals $seals): int
    {
        $done = 0;
        foreach (DB::select('SELECT id::text AS id FROM users WHERE ban_reason IS NOT NULL ORDER BY id LIMIT ?', [self::BATCH]) as $row) {
            $userId = is_object($row) ? ($row->id ?? null) : null;
            if (! is_string($userId)) {
                continue;
            }
            $done += DB::transaction(static function () use ($seals, $userId): int {
                $current = DB::selectOne('SELECT ban_reason, ban_v FROM users WHERE id = ? AND ban_reason IS NOT NULL FOR UPDATE', [$userId]);
                $reason = is_object($current) ? ($current->ban_reason ?? null) : null;
                $version = is_object($current) ? ($current->ban_v ?? null) : null;
                if (! is_string($reason) || ! is_int($version)) {
                    return 0;
                }
                $sealed = $seals->seal(Purpose::BanReason, $userId, $userId, $version + 1, $reason);

                return DB::update(
                    "UPDATE users SET ban_reason_sealed = decode(?, 'hex'), ban_v = ?, ban_reason = NULL WHERE id = ? AND ban_v = ?",
                    [bin2hex($sealed), $version + 1, $userId, $version],
                );
            });
        }

        return $done;
    }

    private function passkeys(Seals $seals): int
    {
        $done = 0;
        foreach (DB::select('SELECT id::text AS id, user_id::text AS user_id, name FROM user_passkeys WHERE name IS NOT NULL ORDER BY id LIMIT ?', [self::BATCH]) as $row) {
            if (! is_object($row) || ! is_string($row->id ?? null) || ! is_string($row->user_id ?? null) || ! is_string($row->name ?? null)) {
                continue;
            }
            $sealed = $seals->seal(Purpose::PasskeyName, $row->user_id, $row->id, 0, $row->name);
            $done += DB::update(
                "UPDATE user_passkeys SET name_sealed = decode(?, 'hex'), name = NULL WHERE id = ? AND name = ?",
                [bin2hex($sealed), $row->id, $row->name],
            );
        }

        return $done;
    }

    private function sessions(Seals $seals): int
    {
        $done = 0;
        foreach (DB::select("SELECT id::text AS id, user_id::text AS user_id, user_agent FROM user_sessions WHERE user_agent <> '' ORDER BY id LIMIT ?", [self::BATCH]) as $row) {
            if (! is_object($row) || ! is_string($row->id ?? null) || ! is_string($row->user_id ?? null) || ! is_string($row->user_agent ?? null)) {
                continue;
            }
            $device = UserAgentSummary::of($row->user_agent) ?? '';
            $sealed = $device === '' ? null : bin2hex($seals->seal(Purpose::SessionSummary, $row->user_id, $row->id, 0, $device));
            $done += DB::update(
                "UPDATE user_sessions SET summary_sealed = decode(?, 'hex'), user_agent = '' WHERE id = ? AND user_agent = ?",
                [$sealed, $row->id, $row->user_agent],
            );
        }

        return $done;
    }

    private function attempts(Tags $tags): int
    {
        $done = 0;
        foreach (DB::select('SELECT id, username FROM login_attempts WHERE username IS NOT NULL OR ip_hash IS NOT NULL ORDER BY id LIMIT ?', [self::BATCH * 10]) as $row) {
            if (! is_object($row) || ! is_int($row->id ?? null)) {
                continue;
            }
            $username = $row->username ?? null;
            $tag = is_string($username) && $username !== '' ? bin2hex($tags->username($username)) : null;
            $done += DB::update(
                "UPDATE login_attempts SET username_tag = coalesce(username_tag, decode(?, 'hex')), username = NULL, ip_hash = NULL WHERE id = ?",
                [$tag, $row->id],
            );
        }

        return $done;
    }
}
