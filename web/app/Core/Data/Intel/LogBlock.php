<?php

declare(strict_types=1);

namespace App\Core\Data\Intel;

use App\Core\Data\Json;

final readonly class LogBlock implements Block
{
    /**
     * @param  array<string, int>  $levels
     * @param  list<list<list<string>>>  $lines
     */
    public function __construct(
        private int $from,
        private int $to,
        public array $levels,
        public array $lines,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data, Scope $scope): self
    {
        Json::exact($data, ['type', 'from', 'to', 'levels', 'lines'], 'log');
        [$from, $to] = $scope->range($data);
        $count = $to - $from + 1;
        $raw = Json::object($data, 'levels');
        Json::exact($raw, Vocabulary::LEVELS, 'levels');
        $levels = [];
        foreach (Vocabulary::LEVELS as $level) {
            $levels[$level] = Json::int($raw, $level, 0, $count);
        }

        return new self($from, $to, $levels, Spans::lines($data, 'lines', Spans::LOG, false, $scope, $count));
    }

    public function from(): int
    {
        return $this->from;
    }

    public function to(): int
    {
        return $this->to;
    }
}
