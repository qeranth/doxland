<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;
use Carbon\CarbonImmutable;

final readonly class Appeal
{
    public const STATUSES = ['open', 'granted', 'denied', 'closed'];

    public const AGAINST = ['hidden', 'removed'];

    public const REASON_MIN = 10;

    public const REASON_MAX = 2000;

    public const NOTE_MAX = 1000;

    /**
     * @param  'hidden'|'removed'  $against
     * @param  'open'|'granted'|'denied'|'closed'  $status
     */
    public function __construct(
        public string $id,
        public string $pasteId,
        public string $ownerName,
        public string $against,
        public string $reason,
        public string $status,
        public CarbonImmutable $createdAt,
        public ?CarbonImmutable $decidedAt,
        public string $decisionNote,
        public ?string $ownerId = null,
        public ?string $decidedBy = null,
        public ?string $decidedByName = null,
        public ?PasteMeta $paste = null,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data, bool $staff = false): self
    {
        $status = Json::enum($data, 'status', self::STATUSES);
        $decidedAt = Json::nullableTime($data, 'decided_at');
        if (($status === 'open') !== ($decidedAt === null)) {
            throw CoreUnavailable::malformed('decided_at');
        }
        $note = Json::string($data, 'decision_note', null, self::NOTE_MAX);
        if ($status === 'denied' && $note === '') {
            throw CoreUnavailable::malformed('decision_note');
        }
        $ownerId = null;
        $decidedBy = null;
        $decidedByName = null;
        if ($staff) {
            $ownerId = Json::string($data, 'owner_id', Json::UUID);
            $decidedBy = Json::nullableString($data, 'decided_by', Json::UUID);
            $decidedByName = Json::nullableString($data, 'decided_by_name', Json::USERNAME);
            if (($decidedBy === null) !== ($decidedByName === null) || (in_array($status, ['granted', 'denied'], true) !== ($decidedBy !== null))) {
                throw CoreUnavailable::malformed('decided_by');
            }
        }
        $paste = null;
        if (array_key_exists('paste', $data) && $data['paste'] !== null) {
            $paste = PasteMeta::fromArray(Json::object($data, 'paste'));
        }
        $pasteId = Json::string($data, 'paste_id', Json::PASTE_ID);
        if ($paste !== null && $paste->id !== $pasteId) {
            throw CoreUnavailable::malformed('paste');
        }

        return new self(
            id: Json::string($data, 'id', Json::UUID),
            pasteId: $pasteId,
            ownerName: Json::string($data, 'owner_name', Json::USERNAME),
            against: Json::enum($data, 'against', self::AGAINST),
            reason: Json::string($data, 'reason', null, self::REASON_MAX),
            status: $status,
            createdAt: Json::time($data, 'created_at'),
            decidedAt: $decidedAt,
            decisionNote: $note,
            ownerId: $ownerId,
            decidedBy: $decidedBy,
            decidedByName: $decidedByName,
            paste: $paste,
        );
    }

    /**
     * @param  list<mixed>  $items
     * @return list<self>
     */
    public static function listFrom(array $items, bool $staff = false): array
    {
        return array_map(static fn (mixed $item): self => self::fromArray(Json::asObject($item, 'appeal'), $staff), $items);
    }
}
