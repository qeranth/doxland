<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;

final readonly class Diff
{
    public const MODES = ['lines', 'coarse'];

    public const MAX_LINES = 5000;

    public const MAX_HUNKS = 5000;

    /**
     * @param  'lines'|'coarse'  $mode
     * @param  list<DiffHunk>  $hunks
     */
    public function __construct(
        public int $from,
        public int $to,
        public string $mode,
        public bool $identical,
        public int $added,
        public int $removed,
        public int $unchanged,
        public array $hunks,
        public bool $truncated,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data, int $from, int $to): self
    {
        if (Json::int($data, 'from', 1, PasteMeta::MAX_REVISION) !== $from || Json::int($data, 'to', 1, PasteMeta::MAX_REVISION) !== $to || $from >= $to) {
            throw CoreUnavailable::malformed('diff');
        }
        $stats = Json::object($data, 'stats');
        $identical = Json::bool($data, 'identical');
        $items = Json::list($data, 'hunks');
        if (count($items) > self::MAX_HUNKS || ($identical && $items !== [])) {
            throw CoreUnavailable::malformed('hunks');
        }
        $hunks = [];
        $lines = 0;
        foreach ($items as $item) {
            $hunk = DiffHunk::fromArray(Json::asObject($item, 'hunk'));
            $lines += count($hunk->lines);
            if ($lines > self::MAX_LINES) {
                throw CoreUnavailable::malformed('hunks');
            }
            $hunks[] = $hunk;
        }
        $added = Json::int($stats, 'added');
        $removed = Json::int($stats, 'removed');
        if ($identical && ($added !== 0 || $removed !== 0)) {
            throw CoreUnavailable::malformed('stats');
        }

        return new self(
            from: $from,
            to: $to,
            mode: Json::enum($data, 'mode', self::MODES),
            identical: $identical,
            added: $added,
            removed: $removed,
            unchanged: Json::int($stats, 'unchanged'),
            hunks: $hunks,
            truncated: Json::bool($data, 'truncated'),
        );
    }
}
