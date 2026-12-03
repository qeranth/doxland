<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;

final readonly class Friend
{
    public const DAY = '/\A20[0-9]{2}-(?:0[1-9]|1[0-2])-(?:0[1-9]|[12][0-9]|3[01])\z/';

    public function __construct(
        public UserRef $user,
        public string $day,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data, string $dayKey): self
    {
        Json::exact($data, ['user', $dayKey], 'friend');

        return new self(UserRef::fromArray(Json::object($data, 'user')), Json::string($data, $dayKey, self::DAY));
    }

    /**
     * @param  list<mixed>  $items
     * @return list<self>
     */
    public static function listFrom(array $items, string $dayKey, int $max): array
    {
        if (count($items) > $max) {
            throw CoreUnavailable::malformed('items');
        }
        $seen = [];
        $out = [];
        foreach ($items as $item) {
            $friend = self::fromArray(Json::asObject($item, 'friend'), $dayKey);
            if (isset($seen[$friend->user->username])) {
                throw CoreUnavailable::malformed('items');
            }
            $seen[$friend->user->username] = true;
            $out[] = $friend;
        }

        return $out;
    }
}
