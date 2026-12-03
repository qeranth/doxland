<?php

declare(strict_types=1);

namespace App\Core\Admin\Data;

use App\Core\Data\Json;
use Carbon\CarbonImmutable;

final readonly class CoreAuditEntry
{
    public const TARGET_TYPES = ['paste', 'comment', 'report', 'flag', 'blocklist', 'ban', 'job', 'appeal', 'note', 'collection', 'user', 'badge', 'channel', 'contest', 'photo', 'crew', 'today'];

    /** @param array<array-key, mixed> $details */
    public function __construct(
        public int $seq,
        public CarbonImmutable $at,
        public string $actorId,
        public string $actorName,
        public string $actorRole,
        public string $action,
        public string $targetType,
        public string $targetId,
        public string $reason,
        public array $details,
        public string $prevHash,
        public string $hash,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        return new self(
            seq: Json::int($data, 'seq', 1),
            at: Json::time($data, 'at'),
            actorId: Json::string($data, 'actor_id', Json::UUID),
            actorName: Json::string($data, 'actor_name', Json::USERNAME),
            actorRole: Json::enum($data, 'actor_role', ['moderator', 'admin']),
            action: Json::string($data, 'action', '/\A[a-z_]+\.[a-z_]+\z/', 64),
            targetType: Json::enum($data, 'target_type', self::TARGET_TYPES),
            targetId: Json::string($data, 'target_id', null, 64),
            reason: Json::string($data, 'reason', null, 500),
            details: Json::object($data, 'details'),
            prevHash: Json::string($data, 'prev_hash', '/\A[0-9a-f]{64}\z/'),
            hash: Json::string($data, 'hash', '/\A[0-9a-f]{64}\z/'),
        );
    }

    /**
     * @param  list<mixed>  $items
     * @return list<self>
     */
    public static function listFrom(array $items): array
    {
        return array_map(static fn (mixed $item): self => self::fromArray(Json::asObject($item, 'audit')), $items);
    }

    public function detailsText(): string
    {
        $parts = [];
        foreach ($this->details as $key => $value) {
            $parts[] = $key.'='.json_encode($value, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE);
        }

        return implode(' ', $parts);
    }
}
