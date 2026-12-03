<?php

declare(strict_types=1);

namespace App\Core\Data;

final readonly class FriendSettings
{
    public const REQUESTS = ['everyone', 'following', 'nobody'];

    public const LIST = ['me', 'friends', 'everyone'];

    /**
     * @param  'everyone'|'following'|'nobody'  $requests
     * @param  'me'|'friends'|'everyone'  $list
     */
    public function __construct(
        public string $requests,
        public string $list,
        public bool $groupAdds,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        Json::exact($data, ['requests', 'list', 'group_adds'], 'friend_settings');

        return new self(Json::enum($data, 'requests', self::REQUESTS), Json::enum($data, 'list', self::LIST), Json::bool($data, 'group_adds'));
    }

    public static function defaults(): self
    {
        return new self('everyone', 'me', true);
    }

    /** @return array{requests: 'everyone'|'following'|'nobody', list: 'me'|'friends'|'everyone', group_adds: bool} */
    public function toArray(): array
    {
        return ['requests' => $this->requests, 'list' => $this->list, 'group_adds' => $this->groupAdds];
    }
}
