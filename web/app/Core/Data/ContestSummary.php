<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;

final readonly class ContestSummary
{
    /** @param value-of<SocialCodes::CONTEST_STATES> $state */
    public function __construct(
        public string $week,
        public string $theme,
        public string $state,
        public int $accepted,
        public ?PasteMeta $winner,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        $state = Json::enum($data, 'state', SocialCodes::CONTEST_STATES);
        $winner = ($data['winner'] ?? null) === null ? null : PasteMeta::fromArray(Json::object($data, 'winner'));
        if ($winner !== null && ($state !== 'final' || $winner->encrypted || $winner->visibility !== 'public' || $winner->purpose !== null)) {
            throw CoreUnavailable::malformed('winner');
        }

        return new self(
            Json::string($data, 'week', SocialCodes::WEEK),
            Json::string($data, 'theme', SocialCodes::THEME_KEY),
            $state,
            Json::int($data, 'accepted', 0, Contest::MAX_ENTRIES),
            $winner,
        );
    }

    /**
     * @param  list<mixed>  $items
     * @return list<self>
     */
    public static function listFrom(array $items): array
    {
        if (count($items) > 100) {
            throw CoreUnavailable::malformed('items');
        }

        return array_map(static fn (mixed $item): self => self::fromArray(Json::asObject($item, 'contest')), $items);
    }
}
