<?php

declare(strict_types=1);

namespace App\Social;

use App\Core\Actor;
use App\Core\CoreClient;
use App\Core\CoreUnavailable;
use App\Core\Data\Json;
use App\Support\Metrics;
use Carbon\CarbonImmutable;
use DateTimeZone;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Log;

final readonly class Directory
{
    public const BATCH = 200;

    public function __construct(
        private CoreClient $core,
        private Metrics $metrics,
    ) {}

    public function pushQuietly(string $userId): bool
    {
        try {
            return $this->push($userId);
        } catch (CoreUnavailable) {
            return false;
        }
    }

    public function push(string $userId): bool
    {
        $row = DB::selectOne(
            <<<'SQL'
                SELECT id::text AS id, username, role, banned_at IS NOT NULL AS banned,
                       to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS"Z"') AS joined_at,
                       directory_version, directory_synced
                FROM users WHERE id = ?
                SQL,
            [$userId],
        );

        return is_object($row) && $this->send($row);
    }

    public function pushPending(int $limit): DirectorySync
    {
        $rows = DB::select(
            <<<'SQL'
                SELECT id::text AS id, username, role, banned_at IS NOT NULL AS banned,
                       to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS"Z"') AS joined_at,
                       directory_version, directory_synced
                FROM users
                WHERE directory_synced < directory_version
                ORDER BY id
                LIMIT ?
                SQL,
            [max(1, min(self::BATCH, $limit))],
        );
        $pushed = 0;
        $failed = 0;
        foreach ($rows as $row) {
            if (! is_object($row)) {
                continue;
            }
            try {
                $sent = $this->send($row);
            } catch (CoreUnavailable) {
                $failed++;

                break;
            }
            if ($sent) {
                $pushed++;
            } else {
                $failed++;
            }
        }

        return new DirectorySync($pushed, $failed, count($rows) === max(1, min(self::BATCH, $limit)));
    }

    private function send(object $row): bool
    {
        $id = $row->id ?? null;
        $username = $row->username ?? null;
        $joined = $row->joined_at ?? null;
        $version = $row->directory_version ?? null;
        $role = $row->role ?? null;
        if (! is_string($id) || ! is_string($username) || ! is_string($joined) || ! is_int($version) || $version < 1
            || ! is_string($role) || ! in_array($role, Actor::ROLES, true)) {
            return false;
        }
        $joinedAt = CarbonImmutable::createFromFormat('Y-m-d\TH:i:s\Z', $joined, new DateTimeZone('UTC'));
        if (! $joinedAt instanceof CarbonImmutable) {
            return false;
        }
        $response = $this->core->post('/users/directory', [
            'user_id' => $id,
            'username' => $username,
            'role' => $role,
            'state' => ($row->banned ?? false) === true ? 'banned' : 'active',
            'joined_at' => $joined,
            'version' => $version,
        ], Actor::service('directory'));
        if (! $response->ok()) {
            Log::warning('directory push refused', ['kind' => 'directory_push', 'core_status' => $response->status, 'code' => $response->errorCode()]);
            $this->metrics->increment('doxland_web_social_total', ['action' => 'directory_push', 'result' => 'refused']);

            return false;
        }
        $acknowledged = Json::int($response->json, 'version', 1);
        if ($acknowledged < $version) {
            $this->metrics->increment('doxland_web_social_total', ['action' => 'directory_push', 'result' => 'stale']);

            return false;
        }
        $this->metrics->increment('doxland_web_social_total', ['action' => 'directory_push', 'result' => 'pushed']);
        DB::update(
            'UPDATE users SET directory_synced = ? WHERE id = ? AND directory_synced < ? AND directory_version >= ?',
            [$version, $id, $version, $version],
        );

        return true;
    }
}
