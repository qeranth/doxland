<?php

declare(strict_types=1);

namespace App\Core\Data;

final readonly class NotificationContest
{
    public function __construct(
        public string $week,
        public string $theme,
        public ?int $place,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        return new self(
            Json::string($data, 'week', SocialCodes::WEEK),
            Json::string($data, 'theme', SocialCodes::THEME_KEY),
            ($data['place'] ?? null) === null ? null : Json::int($data, 'place', 1, 1000),
        );
    }
}
