<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;
use Carbon\CarbonImmutable;

final readonly class LiveEvent
{
    public const KINDS = ['posted', 'today', 'contest_voting', 'contest_results', 'best'];

    /** @param 'posted'|'today'|'contest_voting'|'contest_results'|'best' $kind */
    public function __construct(
        public int $seq,
        public string $kind,
        public CarbonImmutable $at,
        public ?PasteMeta $paste,
        public ?string $week,
        public ?string $theme,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        Json::exact($data, ['seq', 'kind', 'at', 'paste', 'week', 'theme'], 'live_event');
        $kind = Json::enum($data, 'kind', self::KINDS);
        $paste = $data['paste'] === null ? null : PasteMeta::fromArray(Json::object($data, 'paste'));
        $week = Json::nullableString($data, 'week', SocialCodes::WEEK);
        $theme = Json::nullableString($data, 'theme', SocialCodes::THEME_KEY);
        $pasted = in_array($kind, ['posted', 'today'], true);
        if ($pasted !== ($paste !== null) || $pasted === ($week !== null) || ($paste !== null && ! $paste->isListablePublic())
            || ($theme !== null && ! in_array($kind, ['contest_voting', 'contest_results'], true))) {
            throw CoreUnavailable::malformed('live_event');
        }

        return new self(Json::int($data, 'seq', 1), $kind, Json::time($data, 'at'), $paste, $week, $theme);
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
        $events = array_map(static fn (mixed $item): self => self::fromArray(Json::asObject($item, 'live_event')), $items);
        for ($i = 1, $n = count($events); $i < $n; $i++) {
            if ($events[$i]->seq >= $events[$i - 1]->seq) {
                throw CoreUnavailable::malformed('items');
            }
        }

        return $events;
    }

    /** @return array<string, mixed> */
    public function toJson(): array
    {
        $paste = $this->paste;

        return [
            'seq' => $this->seq,
            'kind' => $this->kind,
            'at' => $this->at->utc()->format('Y-m-d\TH:i:s\Z'),
            'week' => $this->week,
            'theme' => $this->theme,
            'paste' => $paste === null ? null : [
                'id' => $paste->id,
                'title' => $paste->title,
                'author' => $paste->ownerRef?->toArray(),
                'lines' => $paste->lineCount,
                'photos' => $paste->photoCount,
            ],
        ];
    }
}
