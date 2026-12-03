<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;
use Carbon\CarbonImmutable;

final readonly class Grant
{
    public const PATTERN = '/\Avg1\.([1-9][0-9]{9})\.([1-9][0-9]{0,3})\.[A-Za-z0-9_-]{43}\z/';

    public const LIFETIME = 60;

    public const CLOCK_SKEW = 5;

    public function __construct(
        public string $token,
        public CarbonImmutable $expiresAt,
        public ?int $viewsLeft,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        $token = Json::string($data, 'token', self::PATTERN, 80);
        $expiresAt = Json::time($data, 'expires_at');
        $exp = self::expiry($token);
        if ($exp === null || $exp !== $expiresAt->getTimestamp()) {
            throw CoreUnavailable::malformed('grant');
        }
        $left = $data['views_left'] ?? null;
        if (! array_key_exists('views_left', $data) || ($left !== null && ! is_int($left))) {
            throw CoreUnavailable::malformed('views_left');
        }

        return new self($token, $expiresAt, $left === null ? null : Json::int($data, 'views_left', 0, PasteMeta::MAX_VIEWS));
    }

    public static function expiry(string $token): ?int
    {
        if (preg_match(self::PATTERN, $token, $match) !== 1 || (int) $match[2] > PasteMeta::MAX_VIEWS) {
            return null;
        }

        return (int) $match[1];
    }

    public static function valid(string $token, int $now): bool
    {
        $exp = self::expiry($token);

        return $exp !== null && $exp > $now && $exp <= $now + self::LIFETIME + self::CLOCK_SKEW;
    }
}
