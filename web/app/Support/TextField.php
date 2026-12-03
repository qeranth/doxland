<?php

declare(strict_types=1);

namespace App\Support;

use InvalidArgumentException;

final readonly class TextField
{
    private const LINE_FORBIDDEN = '/[\p{Cc}\x{061C}\x{200E}\x{200F}\x{2028}-\x{202E}\x{2066}-\x{2069}]/u';

    private const BLOCK_FORBIDDEN = '/[\x{0}-\x{8}\x{B}\x{C}\x{E}-\x{1F}\x{7F}-\x{9F}\x{061C}\x{200E}\x{200F}\x{2028}-\x{202E}\x{2066}-\x{2069}]/u';

    private function __construct(
        public ?string $value,
        public ?string $error,
    ) {}

    public static function line(mixed $input, int $min, int $max): self
    {
        return self::check($input, $min, $max, false);
    }

    public static function block(mixed $input, int $min, int $max): self
    {
        return self::check($input, $min, $max, true);
    }

    public function ok(): bool
    {
        return $this->error === null && $this->value !== null;
    }

    private static function check(mixed $input, int $min, int $max, bool $multiline): self
    {
        if ($min < 0 || $max < $min || $max > 100_000) {
            throw new InvalidArgumentException('Invalid field bounds.');
        }
        if ($input === null) {
            $input = '';
        }
        if (! is_string($input) || mb_strlen($input, '8bit') > $max * 4 + 16) {
            return new self(null, is_string($input) ? 'too_long' : 'invalid');
        }
        if (! mb_check_encoding($input, 'UTF-8')) {
            return new self(null, 'invalid_utf8');
        }
        if (str_contains($input, "\0")) {
            return new self(null, 'contains_nul');
        }
        $value = $multiline ? str_replace("\r\n", "\n", $input) : $input;
        $value = trim($value);
        if (preg_match($multiline ? self::BLOCK_FORBIDDEN : self::LINE_FORBIDDEN, $value) === 1) {
            return new self(null, 'invalid');
        }
        $length = mb_strlen($value);
        if ($length === 0 && $min > 0) {
            return new self(null, 'required');
        }
        if ($length < $min) {
            return new self(null, 'too_short');
        }
        if ($length > $max) {
            return new self(null, 'too_long');
        }

        return new self($value, null);
    }
}
