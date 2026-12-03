<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;

final readonly class ContestEntry
{
    public const HEAD_LINES = 12;

    /** @param list<string> $head */
    public function __construct(
        public PasteMeta $paste,
        public array $head,
        public ?int $votes,
        public ?int $place,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data, bool $final): self
    {
        $votes = ($data['votes'] ?? null) === null ? null : Json::int($data, 'votes', 0, SocialCodes::MAX_COUNT);
        $place = ($data['place'] ?? null) === null ? null : Json::int($data, 'place', 1, Contest::MAX_ENTRIES);
        if (! $final && ($votes !== null || $place !== null)) {
            throw CoreUnavailable::malformed('votes');
        }
        $paste = PasteMeta::fromArray(Json::object($data, 'paste'));
        if ($paste->encrypted || $paste->purpose !== null || $paste->visibility !== 'public' || $paste->hasPassword || $paste->isEphemeral()
            || ($paste->status !== 'active' && ! $final)) {
            throw CoreUnavailable::malformed('entry');
        }

        return new self($paste, Peek::lines(Json::list($data, 'head'), self::HEAD_LINES, 160), $votes, $place);
    }
}
