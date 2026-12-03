<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;
use Carbon\CarbonImmutable;
use DateTimeZone;

final readonly class Pick
{
    public const STATES = ['picked', 'none', 'removed'];

    public const DAY = '/\A20[0-9]{2}-(?:0[1-9]|1[0-2])-(?:0[1-9]|[12][0-9]|3[01])\z/';

    public const MAX_HEAD = 20;

    public const MAX_LINE_CHARS = 512;

    /**
     * @param  'picked'|'none'|'removed'  $state
     * @param  list<string>  $head
     * @param  array{serve: string, w: int, h: int, alt: string}|null  $photo
     */
    public function __construct(
        public string $day,
        public string $state,
        public ?PasteMeta $paste,
        public ?float $score,
        public array $head,
        public ?array $photo,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        Json::exact($data, ['day', 'state', 'paste', 'score', 'head', 'photo'], 'pick');
        $day = self::day(Json::string($data, 'day', self::DAY));
        $state = Json::enum($data, 'state', self::STATES);
        $paste = $data['paste'] === null ? null : PasteMeta::fromArray(Json::object($data, 'paste'));
        $score = $data['score'];
        if ($score !== null && ! ((is_int($score) || is_float($score)) && is_finite((float) $score) && $score >= 0)) {
            throw CoreUnavailable::malformed('score');
        }
        $head = [];
        foreach (Json::list($data, 'head') as $line) {
            if (! is_string($line) || mb_strlen($line) > self::MAX_LINE_CHARS || count($head) >= self::MAX_HEAD) {
                throw CoreUnavailable::malformed('head');
            }
            $head[] = $line;
        }
        $photo = null;
        if ($data['photo'] !== null) {
            $raw = Json::object($data, 'photo');
            Json::exact($raw, ['serve', 'w', 'h', 'alt'], 'photo');
            $photo = [
                'serve' => Json::string($raw, 'serve', PhotoSet::SERVE),
                'w' => Json::int($raw, 'w', 1, 16384),
                'h' => Json::int($raw, 'h', 1, 16384),
                'alt' => Json::string($raw, 'alt', null, PhotoSet::ALT_MAX_CHARS),
            ];
        }
        if (($state === 'picked') !== ($paste !== null) || ($paste !== null && ! $paste->isListablePublic())
            || ($state === 'none' && ($score !== null || $head !== [] || $photo !== null))
            || ($state === 'removed' && ($head !== [] || $photo !== null))) {
            throw CoreUnavailable::malformed('pick');
        }

        return new self($day, $state, $paste, $score === null ? null : (float) $score, $head, $photo);
    }

    /**
     * @param  list<mixed>  $items
     * @return list<self>
     */
    public static function listFrom(array $items, int $max): array
    {
        if (count($items) > $max) {
            throw CoreUnavailable::malformed('items');
        }

        return array_map(static fn (mixed $item): self => self::fromArray(Json::asObject($item, 'pick')), $items);
    }

    public static function day(string $day): string
    {
        $parsed = CarbonImmutable::createFromFormat('!Y-m-d', $day, new DateTimeZone('UTC'));
        if (! $parsed instanceof CarbonImmutable || $parsed->format('Y-m-d') !== $day) {
            throw CoreUnavailable::malformed('day');
        }

        return $day;
    }
}
