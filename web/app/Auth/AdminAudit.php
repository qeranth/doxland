<?php

declare(strict_types=1);

namespace App\Auth;

use App\Models\User;
use App\Seal\Purpose;
use App\Seal\Seals;
use Carbon\CarbonImmutable;
use Illuminate\Support\Facades\DB;
use InvalidArgumentException;
use JsonException;

final readonly class AdminAudit
{
    public const PAGE_SIZE = 50;

    public function __construct(private Seals $seals) {}

    private const SELECT = <<<'SQL'
        SELECT seq,
               to_char(at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.US"Z"') AS at,
               actor_id::text AS actor_id,
               actor_username,
               action,
               target_type,
               target_id,
               details::text AS details,
               translate(encode(details_sealed, 'base64'), E'+/=\n', '-_') AS details_sealed,
               encode(ip_hash, 'hex') AS ip_hash,
               encode(prev_hash, 'hex') AS prev_hash,
               encode(hash, 'hex') AS hash
        FROM admin_audit
        SQL;

    /** @param array<string, string|int|bool|null> $details */
    public function append(User $actor, string $action, string $targetType, string $targetId, array $details, string $ipHashHex): AuditRecord
    {
        if (preg_match('/\A[a-z_]+(\.[a-z_]+)+\z/', $action) !== 1
            || preg_match('/\A[0-9a-f]{32}\z/', $ipHashHex) !== 1
            || $targetType === '' || mb_strlen($targetType) > 32
            || $targetId === '' || mb_strlen($targetId) > 64) {
            throw new InvalidArgumentException('Invalid audit entry.');
        }

        return DB::transaction(function () use ($actor, $action, $targetType, $targetId, $details, $ipHashHex): AuditRecord {
            DB::select('SELECT pg_advisory_xact_lock(7201, 0)');
            $last = DB::selectOne("SELECT encode(hash, 'hex') AS hash FROM admin_audit ORDER BY seq DESC LIMIT 1");
            $prev = is_object($last) && is_string($last->hash ?? null) ? $last->hash : str_repeat('0', 64);
            $now = CarbonImmutable::now('UTC');
            $record = new AuditRecord(
                0,
                $now->format('Y-m-d\TH:i:s.u\Z'),
                $actor->id,
                $actor->username,
                $action,
                $targetType,
                $targetId,
                self::sortRecursive($details),
                $ipHashHex,
                $prev,
                '',
            );
            $sealed = $this->seals->seal(Purpose::AdminAuditDetails, $now->format('Y-m'), $prev, 0, self::encodeDetails($record->details));
            $record = $record->withSealed(rtrim(strtr(base64_encode($sealed), '+/', '-_'), '='));
            $hash = self::hashOf($record);
            $inserted = DB::selectOne(
                <<<'SQL'
                    INSERT INTO admin_audit (at, actor_id, actor_username, action, target_type, target_id, details, details_sealed, ip_hash, prev_hash, hash)
                    VALUES (CAST(? AS timestamptz), ?, ?, ?, ?, ?, '{}'::jsonb, decode(?, 'hex'), decode(?, 'hex'), decode(?, 'hex'), decode(?, 'hex'))
                    RETURNING seq
                    SQL,
                [
                    $record->at,
                    $record->actorId,
                    $record->actorUsername,
                    $record->action,
                    $record->targetType,
                    $record->targetId,
                    bin2hex($sealed),
                    $record->ipHash,
                    $record->prevHash,
                    $hash,
                ],
            );
            $seq = is_object($inserted) ? ($inserted->seq ?? 0) : 0;

            return $record->withStored(is_int($seq) ? $seq : 0, $hash);
        });
    }

    public function verify(): AuditVerification
    {
        $checked = 0;
        $previous = str_repeat('0', 64);
        foreach (DB::cursor(self::SELECT.' ORDER BY seq ASC') as $row) {
            if (! is_object($row)) {
                continue;
            }
            $record = AuditRecord::fromRow($row);
            $checked++;
            if ($record === null
                || ! hash_equals($previous, $record->prevHash)
                || ! hash_equals(self::hashOf($record), $record->hash)) {
                return new AuditVerification(false, $checked, $record === null ? $this->seqOf($row) : $record->seq);
            }
            $previous = $record->hash;
        }

        return new AuditVerification(true, $checked, null);
    }

    /** @return array{items: list<AuditRecord>, next_before: int|null} */
    public function page(?int $before): array
    {
        $rows = $before === null
            ? DB::select(self::SELECT.' ORDER BY seq DESC LIMIT ?', [self::PAGE_SIZE + 1])
            : DB::select(self::SELECT.' WHERE seq < ? ORDER BY seq DESC LIMIT ?', [$before, self::PAGE_SIZE + 1]);
        $items = [];
        foreach ($rows as $row) {
            $record = is_object($row) ? AuditRecord::fromRow($row) : null;
            if ($record !== null) {
                $items[] = $this->opened($record);
            }
        }
        $next = null;
        if (count($items) > self::PAGE_SIZE) {
            $items = array_slice($items, 0, self::PAGE_SIZE);
            $next = $items[self::PAGE_SIZE - 1]->seq;
        }

        return ['items' => $items, 'next_before' => $next];
    }

    public static function canonical(AuditRecord $record): string
    {
        $object = [
            'action' => $record->action,
            'actor_id' => $record->actorId,
            'actor_username' => $record->actorUsername,
            'at' => $record->at,
        ];
        if ($record->sealed === null) {
            $object['details'] = (object) self::sortRecursive($record->details);
        } else {
            $object['details_sealed'] = $record->sealed;
        }
        $object += [
            'ip_hash' => $record->ipHash,
            'target_id' => $record->targetId,
            'target_type' => $record->targetType,
        ];

        return json_encode($object, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR);
    }

    public static function hashOf(AuditRecord $record): string
    {
        return hash('sha256', hex2bin($record->prevHash).self::canonical($record));
    }

    /**
     * @param  array<array-key, mixed>  $value
     * @return array<array-key, mixed>
     */
    public static function sortRecursive(array $value): array
    {
        if (! array_is_list($value)) {
            ksort($value, SORT_STRING);
        }
        foreach ($value as $key => $item) {
            if (is_array($item)) {
                $value[$key] = self::sortRecursive($item);
            }
        }

        return $value;
    }

    private function opened(AuditRecord $record): AuditRecord
    {
        if ($record->sealed === null) {
            return $record;
        }
        $bytes = base64_decode(strtr($record->sealed, '-_', '+/'), true);
        $month = mb_substr($record->at, 0, 7);
        $text = is_string($bytes) ? $this->seals->tryOpen(Purpose::AdminAuditDetails, $month, $record->prevHash, 0, $bytes) : null;
        try {
            $details = $text === null ? null : json_decode($text, true, 32, JSON_THROW_ON_ERROR);
        } catch (JsonException) {
            $details = null;
        }

        return $record->withDetails(is_array($details) ? $details : []);
    }

    /** @param array<array-key, mixed> $details */
    private static function encodeDetails(array $details): string
    {
        try {
            return json_encode((object) $details, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR);
        } catch (JsonException) {
            throw new InvalidArgumentException('Invalid audit details.');
        }
    }

    private function seqOf(object $row): int
    {
        $seq = $row->seq ?? 0;

        return is_int($seq) ? $seq : 0;
    }
}
