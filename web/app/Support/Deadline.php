<?php

declare(strict_types=1);

namespace App\Support;

final class Deadline
{
    public const HEADER = 'X-Doxland-Deadline';

    public const DEFAULT_MS = 30_000;

    public const MAX_MS = 60_000;

    public const MARGIN_MS = 250;

    public const MIN_CALL_MS = 50;

    public const RETRY_MIN_MS = 1_000;

    private const PATTERN = '/\A[1-9][0-9]{0,15}\z/';

    private int $at;

    public function __construct()
    {
        $this->at = Clock::nowMs() + self::DEFAULT_MS;
    }

    public function begin(?string $header, bool $trusted): void
    {
        $now = Clock::nowMs();
        $at = $now + self::DEFAULT_MS;
        if ($trusted && $header !== null && preg_match(self::PATTERN, $header) === 1) {
            $at = (int) $header;
        }
        $this->at = max($now, min($now + self::MAX_MS, $at));
    }

    public function at(): int
    {
        return $this->at;
    }

    public function remainingMs(): int
    {
        return $this->at - Clock::nowMs() - self::MARGIN_MS;
    }

    public function downstream(): string
    {
        return (string) ($this->at - self::MARGIN_MS);
    }
}
