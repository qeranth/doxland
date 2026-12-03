<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;

final readonly class UserStats
{
    /**
     * @param  list<int>  $perMonth
     * @param  list<PasteMeta>  $top
     */
    public function __construct(
        public int $pastes,
        public int $views,
        public int $reactions,
        public int $followers,
        public array $perMonth,
        public array $top,
        public ?int $following = null,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data, string $ownerId): self
    {
        $perMonth = Json::list($data, 'per_month');
        if (count($perMonth) !== 12) {
            throw CoreUnavailable::malformed('per_month');
        }
        $months = [];
        foreach ($perMonth as $value) {
            if (! is_int($value) || $value < 0 || $value > SocialCodes::MAX_COUNT) {
                throw CoreUnavailable::malformed('per_month');
            }
            $months[] = $value;
        }
        $top = PasteMeta::listFrom(Json::list($data, 'top'));
        if (count($top) > 5) {
            throw CoreUnavailable::malformed('top');
        }
        foreach ($top as $paste) {
            if ($paste->ownerId !== $ownerId || $paste->visibility !== 'public' || $paste->encrypted || $paste->purpose !== null) {
                throw CoreUnavailable::malformed('top');
            }
        }

        return new self(
            Json::int($data, 'pastes', 0, SocialCodes::MAX_COUNT),
            Json::int($data, 'views'),
            Json::int($data, 'reactions', 0, SocialCodes::MAX_COUNT),
            Json::int($data, 'followers', 0, SocialCodes::MAX_COUNT),
            $months,
            $top,
            array_key_exists('following', $data) ? Json::int($data, 'following', 0, SocialCodes::MAX_COUNT) : null,
        );
    }
}
