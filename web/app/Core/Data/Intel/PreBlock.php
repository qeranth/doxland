<?php

declare(strict_types=1);

namespace App\Core\Data\Intel;

use App\Core\CoreUnavailable;
use App\Core\Data\Json;

final readonly class PreBlock implements Block
{
    /** @param list<list<list<string>>> $lines */
    public function __construct(
        private int $from,
        private int $to,
        public string $role,
        public string $dir,
        public array $lines,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data, Scope $scope): self
    {
        Json::exact($data, ['type', 'from', 'to', 'role', 'dir', 'lines'], 'pre');
        [$from, $to] = $scope->range($data);
        $role = Json::enum($data, 'role', Vocabulary::ROLES);
        $dir = Json::enum($data, 'dir', Vocabulary::DIRS);
        if ($role !== 'indent' && $dir !== 'ltr') {
            throw CoreUnavailable::malformed('dir');
        }

        return new self($from, $to, $role, $dir, Spans::lines($data, 'lines', Spans::PROSE, false, $scope, $to - $from + 1));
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
