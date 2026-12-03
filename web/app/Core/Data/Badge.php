<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;
use Carbon\CarbonImmutable;

final readonly class Badge
{
    public const PROFILE_MAX = 8;

    /** @param value-of<SocialCodes::BADGES> $badge */
    public function __construct(
        public string $badge,
        public int $times,
        public CarbonImmutable $earnedAt,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        return new self(
            Json::enum($data, 'badge', SocialCodes::BADGES),
            Json::int($data, 'times', 1, 10000),
            Json::time($data, 'earned_at'),
        );
    }

    /**
     * @param  list<mixed>  $items
     * @return list<self>
     */
    public static function listFrom(array $items, int $max = 12): array
    {
        if (count($items) > $max) {
            throw CoreUnavailable::malformed('badges');
        }
        $badges = [];
        foreach ($items as $item) {
            $badge = self::fromArray(Json::asObject($item, 'badge'));
            if (isset($badges[$badge->badge])) {
                throw CoreUnavailable::malformed('badges');
            }
            $badges[$badge->badge] = $badge;
        }

        return array_values($badges);
    }

    /**
     * @param  list<self>  $badges
     * @return list<value-of<SocialCodes::BADGES>>
     */
    public static function missing(array $badges): array
    {
        $have = array_map(static fn (self $badge): string => $badge->badge, $badges);

        return array_values(array_filter(SocialCodes::BADGES, static fn (string $code): bool => ! in_array($code, $have, true)));
    }
}
