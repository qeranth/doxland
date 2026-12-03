<?php

declare(strict_types=1);

namespace App\Core\Data\Intel;

use App\Core\CoreUnavailable;
use App\Core\Data\Json;

final class Scope
{
    private int $spans = 0;

    private int $links = 0;

    public function __construct(
        public readonly string $view,
        public readonly bool $markdown,
        public readonly int $shownLines,
        public readonly int $contentLines,
    ) {}

    /**
     * @param  array<array-key, mixed>  $data
     * @return array{0: int, 1: int}
     */
    public function range(array $data, int $first = 1, ?int $last = null): array
    {
        $last ??= $this->shownLines;
        $from = Json::int($data, 'from', $first, $last);

        return [$from, Json::int($data, 'to', $from, $last)];
    }

    public function spans(int $count): void
    {
        $this->spans += $count;
        if ($this->spans > Limits::SPANS_MAX) {
            throw CoreUnavailable::malformed('spans');
        }
    }

    public function link(): void
    {
        $this->links++;
        if ($this->links > Limits::LINKS_MAX) {
            throw CoreUnavailable::malformed('links');
        }
    }
}
