<?php

declare(strict_types=1);

namespace App\Core\Data;

final readonly class ContestMine
{
    /** @param value-of<SocialCodes::NOT_ELIGIBLE>|null $reason */
    public function __construct(
        public ?ContestMyEntry $entry,
        public ?string $vote,
        public bool $canEnter,
        public bool $canVote,
        public ?string $reason,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        return new self(
            ($data['entry'] ?? null) === null ? null : ContestMyEntry::fromArray(Json::object($data, 'entry')),
            ($data['vote'] ?? null) === null ? null : Json::string($data, 'vote', Json::PASTE_ID),
            Json::bool($data, 'can_enter'),
            Json::bool($data, 'can_vote'),
            ($data['reason'] ?? null) === null ? null : Json::enum($data, 'reason', SocialCodes::NOT_ELIGIBLE),
        );
    }
}
