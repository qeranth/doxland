<?php

declare(strict_types=1);

namespace App\Core\Data;

final readonly class NotificationActor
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
        public string $role = 'user',
        public ?array $style = null,
        public ?array $crew = null,
    ) {}

    /**
     * @param  array<array-key, mixed>  $data
     * @param  array<array-key, mixed>  $notification
     */
    public static function fromArray(array $data, array $notification = []): self
    {
        $username = Json::string($data, 'username', Json::USERNAME);
        $rank = Rank::optional($data, 'rank');
        $ref = UserRef::member($notification, 'actor_ref', $username, $rank) ?? UserRef::plain($username, $rank);

        return new self(
            Json::string($data, 'user_id', Json::UUID),
            $username,
            $ref->rank,
            $ref->role,
            $ref->style,
            $ref->crew,
        );
    }
}
