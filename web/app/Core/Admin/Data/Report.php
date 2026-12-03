<?php

declare(strict_types=1);

namespace App\Core\Admin\Data;

use App\Core\CoreUnavailable;
use App\Core\Data\Json;
use App\Core\Data\PhotoSet;
use Carbon\CarbonImmutable;

final readonly class Report
{
    public const REASONS = ['spam', 'malware', 'phishing', 'personal_data', 'copyright', 'harassment', 'illegal', 'other', 'impersonation', 'inappropriate', 'targeting'];

    public const USER_REASONS = ['harassment', 'spam', 'impersonation', 'other'];

    public const MESSAGE_REASONS = ['harassment', 'spam', 'illegal', 'other'];

    public const CREW_REASONS = ['spam', 'harassment', 'impersonation', 'inappropriate', 'targeting', 'other'];

    public const GROUP_REASONS = ['harassment', 'spam', 'illegal', 'targeting', 'other'];

    public const TARGETS = ['paste', 'comment', 'collection', 'user', 'photo', 'message', 'crew', 'group'];

    public const GID = '/\A[A-Za-z0-9_-]{21}[AQgw]\z/';

    public const STATUSES = ['open', 'resolved', 'dismissed'];

    public const COMMENT_TOKEN_CHARS = 92;

    public const REVIEW_TOKEN = '/\A(?:[A-Za-z0-9_-]{92}|[A-Za-z0-9_-]{177}[AQgw])\z/';

    public function __construct(
        public string $id,
        public ?string $pasteId,
        public ?string $commentId,
        public string $reason,
        public string $details,
        public ?string $reporterId,
        public bool $anonymous,
        public string $status,
        public CarbonImmutable $createdAt,
        public ?CarbonImmutable $resolvedAt,
        public ?string $resolvedBy,
        public ?string $resolutionNote,
        public ?string $collectionId = null,
        public ?string $reviewToken = null,
        public ?string $targetUserId = null,
        public ?string $attId = null,
        public ?string $convId = null,
        public ?string $crewId = null,
        public ?string $groupId = null,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data, ?string $reviewToken = null): self
    {
        $pasteId = Json::nullableString($data, 'paste_id', Json::PASTE_ID);
        $collectionId = array_key_exists('collection_id', $data) ? Json::nullableString($data, 'collection_id', Json::PASTE_ID) : null;
        $commentId = Json::nullableString($data, 'comment_id', Json::UUID);
        $targetUserId = array_key_exists('target_user_id', $data) ? Json::nullableString($data, 'target_user_id', Json::UUID) : null;
        $reason = Json::enum($data, 'reason', self::REASONS);
        $attId = array_key_exists('att_id', $data) ? Json::nullableString($data, 'att_id', PhotoSet::ATT) : null;
        $convId = array_key_exists('conv_id', $data) ? Json::nullableString($data, 'conv_id', Json::UUID) : null;
        $crewId = array_key_exists('crew_id', $data) ? Json::nullableString($data, 'crew_id', Json::UUID) : null;
        $groupId = array_key_exists('group_id', $data) ? Json::nullableString($data, 'group_id', self::GID) : null;
        $targets = ($pasteId !== null ? 1 : 0) + ($collectionId !== null ? 1 : 0) + ($targetUserId !== null ? 1 : 0) + ($convId !== null ? 1 : 0)
            + ($crewId !== null ? 1 : 0) + ($groupId !== null ? 1 : 0);
        if ($targets !== 1 || ($commentId !== null && $pasteId === null)
            || ($attId !== null && ($pasteId === null || $commentId !== null))
            || ($targetUserId !== null && ! in_array($reason, self::USER_REASONS, true))
            || ($convId !== null && ! in_array($reason, self::MESSAGE_REASONS, true))
            || ($crewId !== null && ! in_array($reason, self::CREW_REASONS, true))
            || ($groupId !== null && ! in_array($reason, self::GROUP_REASONS, true))
            || ($reason === 'targeting' && $crewId === null && $groupId === null)
            || ($reason === 'inappropriate' && $crewId === null)
            || ($reason === 'impersonation' && $targetUserId === null && $crewId === null)) {
            throw CoreUnavailable::malformed('target');
        }

        return new self(
            id: Json::string($data, 'id', Json::UUID),
            pasteId: $pasteId,
            commentId: $commentId,
            reason: $reason,
            details: Json::string($data, 'details', null, 1000),
            reporterId: Json::nullableString($data, 'reporter_id', Json::UUID),
            anonymous: Json::bool($data, 'anonymous'),
            status: Json::enum($data, 'status', self::STATUSES),
            createdAt: Json::time($data, 'created_at'),
            resolvedAt: Json::nullableTime($data, 'resolved_at'),
            resolvedBy: Json::nullableString($data, 'resolved_by', Json::UUID),
            resolutionNote: Json::nullableString($data, 'resolution_note', null, 500),
            collectionId: $collectionId,
            reviewToken: self::reviewToken($reviewToken, $pasteId, $commentId === null && $attId === null ? null : ($commentId ?? $attId)),
            targetUserId: $targetUserId,
            attId: $attId,
            convId: $convId,
            crewId: $crewId,
            groupId: $groupId,
        );
    }

    /** @return value-of<self::TARGETS> */
    public function target(): string
    {
        return match (true) {
            $this->targetUserId !== null => 'user',
            $this->collectionId !== null => 'collection',
            $this->convId !== null => 'message',
            $this->crewId !== null => 'crew',
            $this->groupId !== null => 'group',
            $this->attId !== null => 'photo',
            $this->commentId !== null => 'comment',
            default => 'paste',
        };
    }

    public static function reviewToken(?string $token, ?string $pasteId, ?string $itemId): ?string
    {
        if ($token === null || $pasteId === null || preg_match(self::REVIEW_TOKEN, $token) !== 1) {
            return null;
        }
        $shortToken = mb_strlen($token, '8bit') === self::COMMENT_TOKEN_CHARS;

        return $shortToken === ($itemId !== null) ? $token : null;
    }

    /**
     * @param  list<mixed>  $items
     * @return list<self>
     */
    public static function listFrom(array $items): array
    {
        return array_map(static fn (mixed $item): self => self::fromArray(Json::asObject($item, 'report')), $items);
    }
}
