<?php

declare(strict_types=1);

namespace App\Core\Data\Intel;

use App\Core\CoreUnavailable;
use App\Core\Data\Json;

final readonly class Stats
{
    public function __construct(
        public int $bytes,
        public int $chars,
        public int $words,
        public int $lines,
        public int $cjkChars,
        public int $readingSeconds,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        Json::exact($data, ['bytes', 'chars', 'words', 'lines', 'cjk_chars', 'reading_seconds'], 'stats');
        $bytes = Json::int($data, 'bytes', 0, Limits::CONTENT_BYTES_MAX);
        $chars = Json::int($data, 'chars', 0, $bytes);
        $words = Json::int($data, 'words', 0, $chars);
        $reading = Json::int($data, 'reading_seconds', 0, self::ceilDiv(60 * $words, Limits::WORDS_PER_MINUTE));
        if ($reading < self::ceilDiv(60 * $words, Limits::CJK_PER_MINUTE)) {
            throw CoreUnavailable::malformed('reading_seconds');
        }

        return new self(
            $bytes,
            $chars,
            $words,
            Json::int($data, 'lines', 0, max(1, $bytes)),
            Json::int($data, 'cjk_chars', 0, min($chars, $words)),
            $reading,
        );
    }

    private static function ceilDiv(int $dividend, int $divisor): int
    {
        return intdiv($dividend + $divisor - 1, $divisor);
    }
}
