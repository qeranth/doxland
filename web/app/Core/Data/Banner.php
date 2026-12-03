<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;

final readonly class Banner
{
    public const STATES = ['pending', 'shown', 'held', 'hidden'];

    public const MAX_LINES = 12;

    public const MAX_COLUMNS = 80;

    public const MAX_BYTES = 3900;

    public const CHARACTERS = '/\A[\x{0020}-\x{007E}\x{2500}-\x{257F}\n]*\z/u';

    /** @param value-of<self::STATES> $state */
    public function __construct(
        public string $text,
        public string $state,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        $text = Json::string($data, 'text', null, self::MAX_BYTES);
        if (self::problem($text) !== null) {
            throw CoreUnavailable::malformed('banner');
        }

        return new self($text, Json::enum($data, 'state', self::STATES));
    }

    public static function problem(string $text): ?string
    {
        if (mb_strlen($text, '8bit') > self::MAX_BYTES) {
            return 'too_long';
        }
        if (! mb_check_encoding($text, 'UTF-8') || preg_match(self::CHARACTERS, $text) !== 1 || trim($text) === '') {
            return 'invalid';
        }
        $lines = explode("\n", $text);
        if (count($lines) > self::MAX_LINES) {
            return 'too_many_lines';
        }
        foreach ($lines as $line) {
            if (mb_strlen($line, 'UTF-8') > self::MAX_COLUMNS) {
                return 'too_wide';
            }
        }

        return null;
    }

    public static function normalise(string $text): string
    {
        $text = str_replace(["\r\n", "\r"], "\n", $text);
        $lines = array_map(static fn (string $line): string => rtrim($line, ' '), explode("\n", $text));
        while ($lines !== [] && $lines[count($lines) - 1] === '') {
            array_pop($lines);
        }

        return implode("\n", $lines);
    }

    public function shown(): bool
    {
        return $this->state === 'shown';
    }
}
