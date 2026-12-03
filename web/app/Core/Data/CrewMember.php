<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;
use Carbon\CarbonImmutable;

final readonly class CrewMember
{
    /** @param 'owner'|'admin'|'member'|null $role */
    public function __construct(
        public UserRef $user,
        public ?string $role,
        public ?string $joinedDay,
        public ?CarbonImmutable $expiresAt,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function member(array $data): self
    {
        Json::exact($data, ['user', 'user_id', 'role', 'joined_day'], 'crew_member');
        Json::string($data, 'user_id', Json::UUID);

        return new self(UserRef::fromArray(Json::object($data, 'user')), Json::enum($data, 'role', Crew::ROLES), Json::string($data, 'joined_day', DmIdentity::DAY), null);
    }

    /** @param array<array-key, mixed> $data */
    public static function pending(array $data): self
    {
        Json::exact($data, ['user', 'user_id', 'expires_at', 'signed'], 'crew_pending');
        Json::string($data, 'user_id', Json::UUID);
        if ($data['signed'] !== null) {
            Json::bool($data, 'signed');
        }

        return new self(UserRef::fromArray(Json::object($data, 'user')), null, null, Json::time($data, 'expires_at'));
    }

    /**
     * @param  list<mixed>  $items
     * @return list<self>
     */
    public static function members(array $items): array
    {
        if (count($items) > Crew::MAX_MEMBERS) {
            throw CoreUnavailable::malformed('items');
        }

        return self::unique(array_map(static fn (mixed $item): self => self::member(Json::asObject($item, 'crew_member')), $items));
    }

    /**
     * @param  list<mixed>  $items
     * @return list<self>
     */
    public static function pendingList(array $items): array
    {
        if (count($items) > 200) {
            throw CoreUnavailable::malformed('items');
        }

        return self::unique(array_map(static fn (mixed $item): self => self::pending(Json::asObject($item, 'crew_pending')), $items));
    }

    /**
     * @param  list<self>  $list
     * @return list<self>
     */
    private static function unique(array $list): array
    {
        $seen = [];
        foreach ($list as $entry) {
            if (isset($seen[$entry->user->username])) {
                throw CoreUnavailable::malformed('items');
            }
            $seen[$entry->user->username] = true;
        }

        return $list;
    }
}
