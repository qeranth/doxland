<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;
use Carbon\CarbonImmutable;

final readonly class BestWeek
{
    public const MAX_ITEMS = 10;

    /**
     * @param  'so_far'|'final'  $state
     * @param  list<array{position: int, paste: PasteMeta, reactions: array<string, int>, score: string|null}>  $items
     */
    public function __construct(
        public string $week,
        public string $state,
        public ?CarbonImmutable $computedAt,
        public array $items,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data, bool $staff): self
    {
        $items = [];
        $raw = Json::list($data, 'items');
        if (count($raw) > self::MAX_ITEMS) {
            throw CoreUnavailable::malformed('items');
        }
        $positions = [];
        foreach ($raw as $value) {
            $item = Json::asObject($value, 'item');
            $position = Json::int($item, 'position', 1, self::MAX_ITEMS);
            if (isset($positions[$position])) {
                throw CoreUnavailable::malformed('position');
            }
            $positions[$position] = true;
            $score = null;
            if ($staff && array_key_exists('score', $item) && $item['score'] !== null) {
                $score = is_int($item['score']) || is_float($item['score']) ? number_format((float) $item['score'], 4, '.', '') : throw CoreUnavailable::malformed('score');
            }
            $items[] = [
                'position' => $position,
                'paste' => Discovered::check(PasteMeta::fromArray(Json::object($item, 'paste'))),
                'reactions' => Reactions::counts($item['reactions'] ?? [], 'reactions'),
                'score' => $score,
            ];
        }
        usort($items, static fn (array $a, array $b): int => $a['position'] <=> $b['position']);

        return new self(
            Json::string($data, 'week', SocialCodes::WEEK),
            Json::enum($data, 'state', ['so_far', 'final']),
            Json::nullableTime($data, 'computed_at'),
            $items,
        );
    }
}
