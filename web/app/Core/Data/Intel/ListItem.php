<?php

declare(strict_types=1);

namespace App\Core\Data\Intel;

use App\Core\Data\Json;

final readonly class ListItem
{
    /** @param list<list<list<string>>> $lines */
    public function __construct(
        public int $from,
        public int $to,
        public int $depth,
        public ?bool $task,
        public string $dir,
        public array $lines,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data, Scope $scope, int $first, int $last): self
    {
        Json::exact($data, ['from', 'to', 'depth', 'task', 'dir', 'lines'], 'items');
        [$from, $to] = $scope->range($data, $first, $last);

        return new self(
            $from,
            $to,
            Json::int($data, 'depth', 0, Limits::LIST_DEPTH_MAX),
            $data['task'] === null ? null : Json::bool($data, 'task'),
            Json::enum($data, 'dir', Vocabulary::DIRS),
            Spans::lines($data, 'lines', Spans::PROSE, true, $scope, $to - $from + 1),
        );
    }
}
