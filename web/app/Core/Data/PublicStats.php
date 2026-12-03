<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;
use App\Core\Data\Intel\Kind;
use Carbon\CarbonImmutable;
use DateTimeZone;

final readonly class PublicStats
{
    public const DAYS = 30;

    public const MAX_SYNTAXES = 10;

    public const MAX_COUNT = 1_000_000_000_000;

    /**
     * @param  list<array{day: string, pastes: int}>  $days
     * @param  list<array{id: string, name: string, pastes: int}>  $syntaxes
     * @param  array<string, int>  $kinds
     */
    public function __construct(
        public array $days,
        public array $syntaxes,
        public int $activePastes,
        public int $publicPastes,
        public int $pastesLast24h,
        public int $pastes30d,
        public int $collections,
        public CarbonImmutable $computedAt,
        public array $kinds,
        public int $kindsPending,
        public ?int $accounts = null,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data, ?int $accounts = null): self
    {
        $days = [];
        $previous = null;
        $items = Json::list($data, 'days');
        if (count($items) !== self::DAYS) {
            throw CoreUnavailable::malformed('days');
        }
        foreach ($items as $item) {
            $entry = Json::asObject($item, 'day');
            $raw = Json::string($entry, 'day', '/\A[0-9]{4}-[0-9]{2}-[0-9]{2}\z/', 10);
            $day = CarbonImmutable::createFromFormat('!Y-m-d', $raw, new DateTimeZone('UTC'));
            if (! $day instanceof CarbonImmutable || $day->format('Y-m-d') !== $raw || ($previous !== null && ! $day->equalTo($previous->addDay()))) {
                throw CoreUnavailable::malformed('day');
            }
            $previous = $day;
            $days[] = ['day' => $raw, 'pastes' => Json::int($entry, 'pastes', 0, self::MAX_COUNT)];
        }
        $syntaxes = [];
        $list = Json::list($data, 'syntaxes');
        if (count($list) > self::MAX_SYNTAXES) {
            throw CoreUnavailable::malformed('syntaxes');
        }
        foreach ($list as $item) {
            $entry = Json::asObject($item, 'syntax');
            $syntaxes[] = [
                'id' => Json::string($entry, 'id', '/\A[a-z0-9]{1,16}\z/'),
                'name' => Json::string($entry, 'name', null, 64),
                'pastes' => Json::int($entry, 'pastes', 1, self::MAX_COUNT),
            ];
        }
        $rows = Json::list($data, 'kinds');
        if (count($rows) !== count(Kind::cases())) {
            throw CoreUnavailable::malformed('kinds');
        }
        $kinds = [];
        foreach (Kind::cases() as $index => $kind) {
            $entry = Json::asObject($rows[$index], 'kinds');
            Json::exact($entry, ['kind', 'pastes'], 'kinds');
            if (Json::string($entry, 'kind', null, 16) !== $kind->value) {
                throw CoreUnavailable::malformed('kinds');
            }
            $kinds[$kind->value] = Json::int($entry, 'pastes', 0, self::MAX_COUNT);
        }
        $totals = Json::object($data, 'totals');
        $count = static fn (string $key): int => Json::int($totals, $key, 0, self::MAX_COUNT);

        return new self(
            $days,
            $syntaxes,
            $count('active_pastes'),
            $count('public_pastes'),
            $count('pastes_last_24h'),
            $count('pastes_30d'),
            $count('collections'),
            Json::time($data, 'computed_at'),
            $kinds,
            Json::int($data, 'kinds_pending', 0, self::MAX_COUNT),
            $accounts,
        );
    }

    public function maxDay(): int
    {
        return max(0, ...array_map(static fn (array $day): int => $day['pastes'], $this->days));
    }
}
