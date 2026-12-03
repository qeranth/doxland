<?php

declare(strict_types=1);

namespace App\Http\ViewData;

use Carbon\CarbonImmutable;

final readonly class QueueItem
{
    /** @param 'report'|'flag'|'appeal'|'vote'|'photo' $kind */
    public function __construct(
        public string $kind,
        public string $reason,
        public string $priority,
        public int $rank,
        public CarbonImmutable $at,
        public ?string $title,
        public ?string $reporter,
        public string $url,
    ) {}

    public static function reportRank(string $reason): int
    {
        return match ($reason) {
            'illegal', 'personal_data', 'malware', 'phishing' => 60,
            'harassment', 'copyright', 'impersonation', 'inappropriate' => 30,
            default => 10,
        };
    }

    public static function photoRank(?string $holdReason): int
    {
        return match ($holdReason) {
            'document', 'personal_data' => 55,
            default => 35,
        };
    }

    public static function flagRank(string $severity): int
    {
        return match ($severity) {
            'critical' => 50,
            'high' => 40,
            'medium' => 20,
            default => 5,
        };
    }

    /**
     * @param  list<self>  $items
     * @return list<self>
     */
    public static function ordered(array $items, int $limit): array
    {
        usort($items, static fn (self $a, self $b): int => [$b->rank, $a->at->getTimestamp()] <=> [$a->rank, $b->at->getTimestamp()]);

        return array_slice($items, 0, $limit);
    }
}
