<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;
use Carbon\CarbonImmutable;

final readonly class Person
{
    /**
     * @param  'rich'|'elite'|null  $rank
     * @param  'user'|'moderator'|'admin'  $role
     * @param  array{colour: string|null, effect: string}|null  $style
     * @param  array{tag: string}|null  $crew
     */
    public function __construct(
        public string $userId,
        public string $username,
        public ?string $rank,
        public CarbonImmutable $since,
        public string $role = 'user',
        public ?array $style = null,
        public ?array $crew = null,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        $username = Json::string($data, 'username', Json::USERNAME);
        $rank = Rank::optional($data, 'rank');
        $ref = UserRef::member($data, 'user_ref', $username, $rank) ?? UserRef::plain($username, $rank);

        return new self(
            Json::string($data, 'user_id', Json::UUID),
            $username,
            $ref->rank,
            Json::time($data, 'since'),
            $ref->role,
            $ref->style,
            $ref->crew,
        );
    }

    /**
     * @param  list<mixed>  $items
     * @return list<self>
     */
    public static function listFrom(array $items): array
    {
        if (count($items) > 100) {
            throw CoreUnavailable::malformed('items');
        }

        return array_map(static fn (mixed $item): self => self::fromArray(Json::asObject($item, 'person')), $items);
    }
}
