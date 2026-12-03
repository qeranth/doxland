<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;
use Carbon\CarbonImmutable;

final readonly class Conversation
{
    public const STATES = ['request', 'open', 'declined', 'closed'];

    public const MAX_UNREAD = 1_000_000;

    /** @param 'request'|'open'|'declined'|'closed' $state */
    public function __construct(
        public string $conv,
        public UserRef $with,
        public string $peer,
        public string $state,
        public bool $unread,
        public bool $muted,
        public bool $mine,
        public CarbonImmutable $activity,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): ?self
    {
        Json::exact($data, ['conv', 'with', 'user_id', 'state', 'unread', 'muted', 'mine', 'activity'], 'conversation');
        $conv = Json::string($data, 'conv', Json::UUID);
        $peer = Json::string($data, 'user_id', Json::UUID);
        $state = Json::enum($data, 'state', self::STATES);
        $unread = Json::bool($data, 'unread');
        $muted = Json::bool($data, 'muted');
        $mine = Json::bool($data, 'mine');
        $activity = Json::time($data, 'activity');
        if ($data['with'] === null) {
            return null;
        }

        return new self($conv, UserRef::fromArray(Json::object($data, 'with')), $peer, $state, $unread, $muted, $mine, $activity);
    }

    /**
     * @param  list<mixed>  $items
     * @return list<self>
     */
    public static function listFrom(array $items): array
    {
        if (count($items) > 30) {
            throw CoreUnavailable::malformed('items');
        }
        $seen = [];
        $out = [];
        foreach ($items as $item) {
            $conversation = self::fromArray(Json::asObject($item, 'conversation'));
            if ($conversation === null) {
                continue;
            }
            if (isset($seen[$conversation->conv])) {
                throw CoreUnavailable::malformed('items');
            }
            $seen[$conversation->conv] = true;
            $out[] = $conversation;
        }

        return $out;
    }
}
