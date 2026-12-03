<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;
use Carbon\CarbonImmutable;

final readonly class Notification
{
    /**
     * @param  value-of<SocialCodes::NOTIFICATION_TYPES>  $type
     * @param  list<value-of<SocialCodes::REACTIONS>>  $codes
     * @param  value-of<SocialCodes::BADGES>|null  $badge
     * @param  value-of<SocialCodes::EVENTS>|null  $event
     */
    public function __construct(
        public string $id,
        public string $type,
        public CarbonImmutable $createdAt,
        public CarbonImmutable $updatedAt,
        public bool $read,
        public int $count,
        public ?NotificationActor $actor,
        public ?NotificationPaste $paste,
        public ?string $commentId,
        public array $codes,
        public ?int $threshold,
        public ?string $badge,
        public ?NotificationContest $contest,
        public ?string $event,
        public ?string $crewTag = null,
        public ?string $attId = null,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        $type = Json::enum($data, 'type', SocialCodes::NOTIFICATION_TYPES);
        $actor = ($data['actor'] ?? null) === null ? null : NotificationActor::fromArray(Json::object($data, 'actor'), $data);
        $paste = ($data['paste'] ?? null) === null ? null : NotificationPaste::fromArray(Json::object($data, 'paste'));
        $contest = ($data['contest'] ?? null) === null ? null : NotificationContest::fromArray(Json::object($data, 'contest'));
        $codes = ($data['codes'] ?? null) === null ? [] : SocialCodes::reactionList($data, 'codes');
        $threshold = ($data['threshold'] ?? null) === null ? null : Json::int($data, 'threshold', 10, 10000);
        $badge = ($data['badge'] ?? null) === null ? null : Json::enum($data, 'badge', SocialCodes::BADGES);
        $event = ($data['event'] ?? null) === null ? null : Json::enum($data, 'event', SocialCodes::EVENTS);
        $crew = ($data['crew'] ?? null) === null ? null : Json::object($data, 'crew');
        $crewTag = $crew === null ? null : Json::string($crew, 'tag', UserRef::CREW_TAG);
        $attId = ($data['att_id'] ?? null) === null ? null : Json::string($data, 'att_id', PhotoSet::ATT);
        if (($type === 'reaction') !== ($codes !== [])
            || ($type === 'milestone') !== ($threshold !== null)
            || ($threshold !== null && ! in_array($threshold, SocialCodes::THRESHOLDS, true))
            || ($type === 'badge') !== ($badge !== null)
            || in_array($type, SocialCodes::EVENT_TYPES, true) !== ($event !== null)
            || ($type === 'photo' && ($attId === null || $paste === null || ! in_array($event, SocialCodes::PHOTO_EVENTS, true)))
            || ($type !== 'photo' && $attId !== null)
            || ($crewTag !== null && ! in_array($type, SocialCodes::CREW_TYPES, true))
            || ($type === 'today' && $paste === null)
            || ($type === 'contest' && $contest === null)
            || (self::social($type) && (in_array($type, SocialCodes::SEALED_ACTOR_TYPES, true) !== ($actor !== null)
                || $paste !== null || $contest !== null || $crewTag !== null || ($data['comment_id'] ?? null) !== null))) {
            throw CoreUnavailable::malformed('notification');
        }
        $createdAt = Json::time($data, 'created_at');
        $updatedAt = Json::time($data, 'updated_at');
        if ($updatedAt->lessThan($createdAt)) {
            throw CoreUnavailable::malformed('updated_at');
        }

        return new self(
            Json::string($data, 'id', Json::UUID),
            $type,
            $createdAt,
            $updatedAt,
            Json::bool($data, 'read'),
            Json::int($data, 'count', 1, 1_000_000),
            $actor,
            $paste,
            ($data['comment_id'] ?? null) === null ? null : Json::string($data, 'comment_id', Json::UUID),
            $codes,
            $threshold,
            $badge,
            $contest,
            $event,
            $crewTag,
            $attId,
        );
    }

    public static function social(string $type): bool
    {
        return $type === 'message_waiting' || in_array($type, SocialCodes::FRIEND_TYPES, true) || in_array($type, SocialCodes::GROUP_TYPES, true);
    }

    /**
     * @param  list<mixed>  $items
     * @return list<self>
     */
    public static function listFrom(array $items): array
    {
        if (count($items) > 200) {
            throw CoreUnavailable::malformed('items');
        }

        return array_map(static fn (mixed $item): self => self::fromArray(Json::asObject($item, 'notification')), $items);
    }
}
