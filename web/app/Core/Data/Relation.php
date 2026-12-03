<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;

final readonly class Relation
{
    public const CONVERSATION_STATES = ['request', 'open', 'declined', 'closed'];

    /** @param 'request'|'open'|'declined'|'closed'|null $conversation */
    public function __construct(
        public bool $following,
        public bool $blocked,
        public bool $canMessage = false,
        public ?string $conversation = null,
        public ?FriendRelation $friend = null,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        $known = ['following', 'blocked', 'can_message', 'conversation', 'friend'];
        foreach (array_keys($data) as $key) {
            if (! in_array($key, $known, true)) {
                throw CoreUnavailable::malformed('relation');
            }
        }
        $blocked = Json::bool($data, 'blocked');
        $canMessage = array_key_exists('can_message', $data) && Json::bool($data, 'can_message');
        $conversation = array_key_exists('conversation', $data) ? Json::nullableEnum($data, 'conversation', self::CONVERSATION_STATES) : null;
        $friend = array_key_exists('friend', $data) ? FriendRelation::fromArray(Json::object($data, 'friend')) : null;
        if ($blocked && ($canMessage || ($friend !== null && ($friend->state === 'friends' || $friend->canRequest)))) {
            throw CoreUnavailable::malformed('relation');
        }

        return new self(Json::bool($data, 'following'), $blocked, $canMessage, $conversation, $friend);
    }

    /** @return array{following: bool, blocked: bool, can_message: bool, conversation: 'request'|'open'|'declined'|'closed'|null} */
    public function toArray(): array
    {
        return ['following' => $this->following, 'blocked' => $this->blocked, 'can_message' => $this->canMessage, 'conversation' => $this->conversation];
    }
}
