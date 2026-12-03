<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;
use Carbon\CarbonImmutable;

final readonly class ModContest
{
    public const MAX_HELD = 1000;

    /**
     * @param  list<array{pasteId: string, userId: string, username: string|null, state: value-of<SocialCodes::ENTRY_STATES>, votes: int, place: int|null, enteredAt: CarbonImmutable, head: list<string>}>  $entries
     * @param  list<array{id: string, voterId: string, username: string|null, pasteId: string, group: int, castAt: CarbonImmutable}>  $held
     */
    public function __construct(
        public Contest $contest,
        public array $entries,
        public array $held,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        $contest = Json::object($data, 'contest');
        $rawEntries = Json::list($contest, 'entries');
        if (count($rawEntries) > Contest::MAX_ENTRIES) {
            throw CoreUnavailable::malformed('entries');
        }
        $entries = [];
        $seen = [];
        foreach ($rawEntries as $value) {
            $entry = self::entry(Json::asObject($value, 'entry'));
            if (isset($seen[$entry['pasteId']])) {
                throw CoreUnavailable::malformed('entries');
            }
            $seen[$entry['pasteId']] = true;
            $entries[] = $entry;
        }
        $held = [];
        $rawHeld = Json::list($data, 'held');
        if (count($rawHeld) > self::MAX_HELD) {
            throw CoreUnavailable::malformed('held');
        }
        foreach ($rawHeld as $value) {
            $vote = Json::asObject($value, 'vote');
            if (array_key_exists('ip_tag', $vote) || array_key_exists('ip', $vote)) {
                throw CoreUnavailable::malformed('held');
            }
            $held[] = [
                'id' => Json::string($vote, 'id', Json::UUID),
                'voterId' => Json::string($vote, 'voter_id', Json::UUID),
                'username' => Json::nullableString($vote, 'username', Json::USERNAME),
                'pasteId' => Json::string($vote, 'paste_id', Json::PASTE_ID),
                'group' => Json::int($vote, 'group', 1, self::MAX_HELD),
                'castAt' => Json::time($vote, 'cast_at'),
            ];
        }

        return new self(Contest::fromArray(['entries' => []] + $contest), $entries, $held);
    }

    /**
     * @param  array<array-key, mixed>  $entry
     * @return array{pasteId: string, userId: string, username: string|null, state: value-of<SocialCodes::ENTRY_STATES>, votes: int, place: int|null, enteredAt: CarbonImmutable, head: list<string>}
     */
    private static function entry(array $entry): array
    {
        $paste = PasteMeta::fromArray(Json::object($entry, 'paste'));
        if ($paste->encrypted || $paste->purpose !== null || $paste->ownerId === null) {
            throw CoreUnavailable::malformed('entry');
        }

        return [
            'pasteId' => $paste->id,
            'userId' => $paste->ownerId,
            'username' => $paste->ownerName,
            'state' => Json::enum($entry, 'state', SocialCodes::ENTRY_STATES),
            'votes' => Json::int($entry, 'votes', 0, SocialCodes::MAX_COUNT),
            'place' => ($entry['place'] ?? null) === null ? null : Json::int($entry, 'place', 1, Contest::MAX_ENTRIES),
            'enteredAt' => $paste->createdAt,
            'head' => Peek::lines(Json::list($entry, 'head'), ContestEntry::HEAD_LINES, 160),
        ];
    }
}
