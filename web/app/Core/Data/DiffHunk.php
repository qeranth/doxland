<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;

final readonly class DiffHunk
{
    public const MAX_LINE_NUMBER = 2_097_153;

    /** @param list<DiffLine> $lines */
    public function __construct(
        public int $oldStart,
        public int $oldCount,
        public int $newStart,
        public int $newCount,
        public array $lines,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        $items = Json::list($data, 'lines');
        if ($items === [] || count($items) > Diff::MAX_LINES) {
            throw CoreUnavailable::malformed('lines');
        }
        $lines = [];
        foreach ($items as $item) {
            if (! is_array($item) || ! array_is_list($item)) {
                throw CoreUnavailable::malformed('line');
            }
            $lines[] = DiffLine::fromList($item);
        }

        return new self(
            Json::int($data, 'old_start', 0, self::MAX_LINE_NUMBER),
            Json::int($data, 'old_count', 0, self::MAX_LINE_NUMBER),
            Json::int($data, 'new_start', 0, self::MAX_LINE_NUMBER),
            Json::int($data, 'new_count', 0, self::MAX_LINE_NUMBER),
            $lines,
        );
    }

    public function header(): string
    {
        return '@@ -'.$this->oldStart.','.$this->oldCount.' +'.$this->newStart.','.$this->newCount.' @@';
    }
}
