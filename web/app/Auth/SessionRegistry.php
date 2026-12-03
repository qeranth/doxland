<?php

declare(strict_types=1);

namespace App\Auth;

use App\Core\EventsApi;
use App\Keyd\DataKey;
use App\Keyd\Domain;
use App\Models\User;
use App\Seal\ObjectKeys;
use App\Seal\Purpose;
use App\Seal\SealFailure;
use App\Seal\Seals;
use Carbon\CarbonImmutable;
use Illuminate\Http\Request;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Str;

final readonly class SessionRegistry
{
    public const KEY = 'doxland.sk';

    public const ABSOLUTE_LIFETIME = 43200;

    public const TOUCH_INTERVAL = 60;

    public function __construct(
        private Seals $seals,
        private EventsApi $events,
    ) {}

    public function start(Request $request, User $user): void
    {
        $key = random_bytes(32);
        $request->session()->put(self::KEY, bin2hex($key));
        $id = mb_strtolower((string) Str::uuid7());
        $device = UserAgentSummary::of(self::userAgent($request->userAgent())) ?? '';
        $sealed = $device === '' ? null : bin2hex($this->seals->seal(Purpose::SessionSummary, $user->id, $id, 0, $device));
        DB::insert(
            "INSERT INTO user_sessions (id, user_id, key_hash, summary_sealed) VALUES (?, ?, decode(?, 'hex'), decode(?, 'hex'))",
            [$id, $user->id, hash('sha256', $key), $sealed],
        );
    }

    public function current(Request $request, User $user): ?RegisteredSession
    {
        $keyHash = $this->keyHash($request);
        if ($keyHash === null) {
            return null;
        }
        $row = DB::selectOne(
            <<<'SQL'
                SELECT id::text AS id, created_at, last_seen_at
                FROM user_sessions
                WHERE key_hash = decode(?, 'hex') AND user_id = ? AND revoked_at IS NULL
                SQL,
            [$keyHash, $user->id],
        );

        return is_object($row) ? RegisteredSession::fromRow($row, '') : null;
    }

    public function touch(RegisteredSession $session): void
    {
        DB::update(
            "UPDATE user_sessions SET last_seen_at = date_trunc('minute', now()) WHERE id = ? AND revoked_at IS NULL",
            [$session->id],
        );
    }

    public function isExpired(RegisteredSession $session, CarbonImmutable $now): bool
    {
        return $session->createdAt->addSeconds(self::ABSOLUTE_LIFETIME)->lessThanOrEqualTo($now);
    }

    public function needsTouch(RegisteredSession $session, CarbonImmutable $now): bool
    {
        return $session->lastSeenAt->addSeconds(self::TOUCH_INTERVAL)->lessThanOrEqualTo($now);
    }

    /** @return list<RegisteredSession> */
    public function active(User $user): array
    {
        $rows = DB::select(
            <<<'SQL'
                SELECT id::text AS id, summary_sealed, user_agent, created_at, last_seen_at
                FROM user_sessions
                WHERE user_id = ? AND revoked_at IS NULL AND created_at > now() - make_interval(secs => ?)
                ORDER BY last_seen_at DESC, id DESC
                LIMIT 100
                SQL,
            [$user->id, self::ABSOLUTE_LIFETIME],
        );
        $key = $this->seals->keys()->find(Domain::User, $user->id);
        $sessions = [];
        foreach ($rows as $row) {
            if (is_object($row)) {
                $sessions[] = RegisteredSession::fromRow($row, $this->device($row, $key));
            }
        }

        return $sessions;
    }

    public function countActive(User $user): int
    {
        $row = DB::selectOne(
            'SELECT count(*) AS n FROM user_sessions WHERE user_id = ? AND revoked_at IS NULL AND created_at > now() - make_interval(secs => ?)',
            [$user->id, self::ABSOLUTE_LIFETIME],
        );
        $count = is_object($row) ? ($row->n ?? 0) : 0;

        return is_int($count) ? $count : 0;
    }

    public function revoke(User $user, string $sessionId): bool
    {
        return $this->revoked(DB::select(
            'UPDATE user_sessions SET revoked_at = now() WHERE id = ? AND user_id = ? AND revoked_at IS NULL RETURNING id',
            [$sessionId, $user->id],
        )) === 1;
    }

    public function revokeAll(string $userId, ?string $exceptId = null): int
    {
        if ($exceptId === null) {
            return $this->revoked(DB::select('UPDATE user_sessions SET revoked_at = now() WHERE user_id = ? AND revoked_at IS NULL RETURNING id', [$userId]));
        }

        return $this->revoked(DB::select(
            'UPDATE user_sessions SET revoked_at = now() WHERE user_id = ? AND id <> ? AND revoked_at IS NULL RETURNING id',
            [$userId, $exceptId],
        ));
    }

    public function end(Request $request): void
    {
        $keyHash = $this->keyHash($request);
        if ($keyHash !== null) {
            $this->revoked(DB::select(
                "UPDATE user_sessions SET revoked_at = now() WHERE key_hash = decode(?, 'hex') AND revoked_at IS NULL RETURNING id",
                [$keyHash],
            ));
        }
        $request->session()->forget(self::KEY);
    }

    /** @param array<array-key, mixed> $rows */
    private function revoked(array $rows): int
    {
        $ids = [];
        foreach ($rows as $row) {
            $id = is_object($row) ? ($row->id ?? null) : null;
            if (is_string($id)) {
                $ids[] = $id;
            }
        }
        if ($ids !== []) {
            DB::afterCommit(fn () => $this->events->revoke($ids));
        }

        return count($ids);
    }

    public static function userAgent(?string $header): string
    {
        $text = mb_scrub((string) $header, 'UTF-8');
        $text = (string) preg_replace('/[\p{Cc}\p{Cf}]/u', '', $text);

        return mb_substr($text, 0, 160);
    }

    private function device(object $row, ?DataKey $key): string
    {
        $sealed = ObjectKeys::bytes($row->summary_sealed ?? null);
        $id = $row->id ?? null;
        if ($sealed !== null && is_string($id)) {
            try {
                return $this->seals->openWith(Purpose::SessionSummary, $key, $id, 0, $sealed);
            } catch (SealFailure) {
                return '';
            }
        }
        $legacy = $row->user_agent ?? null;

        return is_string($legacy) && $legacy !== '' ? (UserAgentSummary::of($legacy) ?? '') : '';
    }

    private function keyHash(Request $request): ?string
    {
        $key = $request->session()->get(self::KEY);
        if (! is_string($key) || preg_match('/\A[0-9a-f]{64}\z/', $key) !== 1) {
            return null;
        }

        return hash('sha256', (string) hex2bin($key));
    }
}
