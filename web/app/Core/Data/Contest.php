<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;
use Carbon\CarbonImmutable;

final readonly class Contest
{
    public const MAX_ENTRIES = 500;

    /**
     * @param  value-of<SocialCodes::CONTEST_STATES>  $state
     * @param  list<ContestEntry>  $entries
     */
    public function __construct(
        public string $week,
        public string $theme,
        public string $state,
        public CarbonImmutable $opensAt,
        public CarbonImmutable $entryClosesAt,
        public CarbonImmutable $votingClosesAt,
        public CarbonImmutable $finalAt,
        public array $entries,
        public ContestMine $mine,
        public int $accepted,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        $state = Json::enum($data, 'state', SocialCodes::CONTEST_STATES);
        $raw = Json::list($data, 'entries');
        if (count($raw) > self::MAX_ENTRIES) {
            throw CoreUnavailable::malformed('entries');
        }
        $entries = array_map(static fn (mixed $entry): ContestEntry => ContestEntry::fromArray(Json::asObject($entry, 'entry'), $state === 'final'), $raw);
        $opensAt = Json::time($data, 'opens_at');
        $entryClosesAt = Json::time($data, 'entry_closes_at');
        $votingClosesAt = Json::time($data, 'voting_closes_at');
        $finalAt = Json::time($data, 'final_at');
        if (! ($opensAt < $entryClosesAt && $entryClosesAt <= $votingClosesAt && $votingClosesAt <= $finalAt)) {
            throw CoreUnavailable::malformed('schedule');
        }

        return new self(
            Json::string($data, 'week', SocialCodes::WEEK),
            Json::string($data, 'theme', SocialCodes::THEME_KEY),
            $state,
            $opensAt,
            $entryClosesAt,
            $votingClosesAt,
            $finalAt,
            $entries,
            ContestMine::fromArray(Json::object($data, 'mine')),
            Json::int($data, 'accepted', 0, self::MAX_ENTRIES),
        );
    }

    public function hasEntry(string $pasteId): bool
    {
        foreach ($this->entries as $entry) {
            if ($entry->paste->id === $pasteId) {
                return true;
            }
        }

        return false;
    }
}
