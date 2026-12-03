<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;

final readonly class GroupMember
{
    /**
     * @param  'owner'|'admin'|'member'  $role
     * @param  'member'|'invited'  $state
     */
    public function __construct(
        public UserRef $user,
        public string $role,
        public string $state,
        public string $joined,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        Json::exact($data, ['user', 'role', 'state', 'joined_day'], 'group_member');
        $role = Json::enum($data, 'role', GroupSummary::ROLES);
        $state = Json::enum($data, 'state', GroupSummary::STATES);
        if ($state === 'invited' && $role !== 'member') {
            throw CoreUnavailable::malformed('group_member');
        }

        return new self(UserRef::fromArray(Json::object($data, 'user')), $role, $state, Json::string($data, 'joined_day', Friend::DAY));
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
        $owners = 0;
        $out = [];
        foreach ($items as $item) {
            $member = self::fromArray(Json::asObject($item, 'group_member'));
            if (isset($seen[$member->user->username])) {
                throw CoreUnavailable::malformed('items');
            }
            $seen[$member->user->username] = true;
            $owners += $member->role === 'owner' ? 1 : 0;
            $out[] = $member;
        }
        if ($owners > 1) {
            throw CoreUnavailable::malformed('items');
        }

        return $out;
    }
}
