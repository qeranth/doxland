<?php

declare(strict_types=1);

namespace App\Support;

use InvalidArgumentException;
use SensitiveParameter;

final class MaskedTokens
{
    public const MAX_RAW_BYTES = 96;

    public const MAX_REGISTERED = 64;

    public const MASKED = '/\A[A-Za-z0-9_-]{4,256}\z/';

    /** @var array<string, bool> */
    private array $registered = [];

    public static function mask(#[SensitiveParameter] string $raw): string
    {
        $length = mb_strlen($raw, '8bit');
        if ($length < 1 || $length > self::MAX_RAW_BYTES) {
            throw new InvalidArgumentException('A token to mask has 1 to 96 bytes.');
        }
        $mask = random_bytes($length);

        return self::base64url($mask.($raw ^ $mask));
    }

    public static function unmask(#[SensitiveParameter] mixed $masked): ?string
    {
        if (! is_string($masked) || preg_match(self::MASKED, $masked) !== 1) {
            return null;
        }
        $bytes = base64_decode(strtr($masked, '-_', '+/'), true);
        if (! is_string($bytes) || self::base64url($bytes) !== $masked) {
            return null;
        }
        $length = mb_strlen($bytes, '8bit');
        if ($length < 2 || $length % 2 !== 0 || $length / 2 > self::MAX_RAW_BYTES) {
            return null;
        }
        $half = intdiv($length, 2);

        return mb_substr($bytes, 0, $half, '8bit') ^ mb_substr($bytes, $half, null, '8bit');
    }

    public static function matches(#[SensitiveParameter] mixed $masked, #[SensitiveParameter] string $expected): bool
    {
        $raw = self::unmask($masked);

        return $raw !== null && $expected !== '' && hash_equals($expected, $raw);
    }

    public function register(#[SensitiveParameter] string $raw, bool $oneTime = false): void
    {
        $length = mb_strlen($raw, '8bit');
        if ($length < 16 || $length > self::MAX_RAW_BYTES || preg_match('/\A[A-Za-z0-9_-]+\z/', $raw) !== 1) {
            throw new InvalidArgumentException('Only a url-safe token of 16 to 96 characters is masked.');
        }
        if (! array_key_exists($raw, $this->registered) && count($this->registered) >= self::MAX_REGISTERED) {
            throw new InvalidArgumentException('Too many tokens in one response.');
        }
        $this->registered[$raw] = ($this->registered[$raw] ?? false) || $oneTime;
    }

    /** @return list<string> */
    public function registered(): array
    {
        return array_keys($this->registered);
    }

    public function hasOneTime(): bool
    {
        return in_array(true, $this->registered, true);
    }

    public function forget(): void
    {
        $this->registered = [];
    }

    public static function base64url(string $bytes): string
    {
        return rtrim(strtr(base64_encode($bytes), '+/', '-_'), '=');
    }

    public static function decode(string $value, int $bytes): ?string
    {
        if (preg_match('/\A[A-Za-z0-9_-]+\z/', $value) !== 1) {
            return null;
        }
        $decoded = base64_decode(strtr($value, '-_', '+/'), true);
        if (! is_string($decoded) || mb_strlen($decoded, '8bit') !== $bytes || self::base64url($decoded) !== $value) {
            return null;
        }

        return $decoded;
    }
}
