<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;

final readonly class FriendRelation
{
    public const STATES = ['none', 'sent', 'received', 'friends'];

    public const MAX_COUNT = 1000;

    /** @param 'none'|'sent'|'received'|'friends' $state */
    public function __construct(
        public string $state,
        public bool $canRequest,
        public ?int $count = null,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        $withCount = array_key_exists('count', $data);
        Json::exact($data, $withCount ? ['state', 'can_request', 'count'] : ['state', 'can_request'], 'friend');
        $state = Json::enum($data, 'state', self::STATES);
        $canRequest = Json::bool($data, 'can_request');
        if ($canRequest && $state !== 'none') {
            throw CoreUnavailable::malformed('friend');
        }
        $count = $withCount && $data['count'] !== null ? Json::int($data, 'count', 0, self::MAX_COUNT) : null;

        return new self($state, $canRequest, $count);
    }

    public static function none(): self
    {
        return new self('none', false);
    }

    /** @return array{state: 'none'|'sent'|'received'|'friends', can_request: bool} */
    public function toArray(): array
    {
        return ['state' => $this->state, 'can_request' => $this->canRequest];
    }
}
