<?php

declare(strict_types=1);

namespace App\Core\Data;

use Carbon\CarbonImmutable;

final readonly class DiscoverHome
{
    /**
     * @param  list<PasteMeta>  $recent
     * @param  list<PasteMeta>  $trending
     * @param  list<PasteMeta>  $best
     * @param  array{week: string, theme: string, state: value-of<SocialCodes::CONTEST_STATES>, closesAt: CarbonImmutable|null}|null  $contest
     */
    public function __construct(
        public array $recent,
        public array $trending,
        public array $best,
        public ?array $contest,
    ) {}

    public static function empty(): self
    {
        return new self([], [], [], null);
    }

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        $contest = null;
        if (($data['contest'] ?? null) !== null) {
            $object = Json::object($data, 'contest');
            $contest = [
                'week' => Json::string($object, 'week', SocialCodes::WEEK),
                'theme' => Json::string($object, 'theme', SocialCodes::THEME_KEY),
                'state' => Json::enum($object, 'state', SocialCodes::CONTEST_STATES),
                'closesAt' => Json::nullableTime($object, 'closes_at'),
            ];
        }

        return new self(
            Discovered::from($data, 'recent', 10),
            Discovered::from($data, 'trending', 5),
            Discovered::from($data, 'best', 5),
            $contest,
        );
    }
}
