<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;
use Carbon\CarbonImmutable;

final readonly class GroupSummary
{
    public const GID = '/\A[A-Za-z0-9_-]{21}[AQgw]\z/';

    public const FAMILIES = ['group', 'crew'];

    public const ROLES = ['owner', 'admin', 'member'];

    public const STATES = ['member', 'invited'];

    public const MAX_MEMBERS = 100;

    public const MAX_EPOCH = 2_147_483_647;

    public const MEMBERS = ['gid', 'family', 'crew_tag', 'role', 'state', 'members', 'epoch', 'state_version', 'unread', 'muted', 'rotation_due', 'activity_minute'];

    /**
     * @param  'group'|'crew'  $family
     * @param  'owner'|'admin'|'member'  $role
     * @param  'member'|'invited'  $state
     */
    public function __construct(
        public string $gid,
        public string $family,
        public ?string $crewTag,
        public string $role,
        public string $state,
        public int $members,
        public int $epoch,
        public int $stateVersion,
        public bool $unread,
        public bool $muted,
        public bool $rotationDue,
        public CarbonImmutable $activity,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data, string $what = 'group_summary'): self
    {
        Json::exact($data, self::MEMBERS, $what);

        return self::fields($data);
    }

    /** @param array<array-key, mixed> $data */
    public static function fields(array $data): self
    {
        $family = Json::enum($data, 'family', self::FAMILIES);
        $tag = Json::nullableString($data, 'crew_tag', UserRef::CREW_TAG);
        $role = Json::enum($data, 'role', self::ROLES);
        $state = Json::enum($data, 'state', self::STATES);
        $stateVersion = Json::int($data, 'state_version', 0, self::MAX_EPOCH);
        if (($family === 'crew') !== ($tag !== null) || ($family === 'crew' && $stateVersion !== 0) || ($state === 'invited' && $role !== 'member')) {
            throw CoreUnavailable::malformed('group');
        }

        return new self(
            Json::string($data, 'gid', self::GID),
            $family,
            $tag,
            $role,
            $state,
            Json::int($data, 'members', 0, self::MAX_MEMBERS),
            Json::int($data, 'epoch', 1, self::MAX_EPOCH),
            $stateVersion,
            Json::bool($data, 'unread'),
            Json::bool($data, 'muted'),
            Json::bool($data, 'rotation_due'),
            Json::time($data, 'activity_minute'),
        );
    }

    /**
     * @param  list<mixed>  $items
     * @return list<self>
     */
    public static function listFrom(array $items, int $max): array
    {
        if (count($items) > $max) {
            throw CoreUnavailable::malformed('items');
        }
        $seen = [];
        $out = [];
        foreach ($items as $item) {
            $group = self::fromArray(Json::asObject($item, 'group_summary'));
            if (isset($seen[$group->gid])) {
                throw CoreUnavailable::malformed('items');
            }
            $seen[$group->gid] = true;
            $out[] = $group;
        }

        return $out;
    }

    public function canManage(): bool
    {
        return $this->state === 'member' && ($this->role === 'owner' || $this->role === 'admin');
    }

    /** @return array{gid: string, family: 'group'|'crew', crew_tag: string|null, role: 'owner'|'admin'|'member', state: 'member'|'invited', members: int, epoch: int, state_version: int, unread: bool, muted: bool, rotation_due: bool, activity_minute: string} */
    public function toArray(): array
    {
        return [
            'gid' => $this->gid,
            'family' => $this->family,
            'crew_tag' => $this->crewTag,
            'role' => $this->role,
            'state' => $this->state,
            'members' => $this->members,
            'epoch' => $this->epoch,
            'state_version' => $this->stateVersion,
            'unread' => $this->unread,
            'muted' => $this->muted,
            'rotation_due' => $this->rotationDue,
            'activity_minute' => $this->activity->utc()->format('Y-m-d\TH:i:s\Z'),
        ];
    }
}
